// Campaign state for the manual benchmark. One file is the source of truth for
// "what was already run"; runs.jsonl is append-only evidence. A paused provider
// is resumed explicitly, never by a plain --resume.
import { appendFile, mkdir, readFile, rename, rm, writeFile } from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';

export const repoRoot = path.resolve('.');
export const notesRoot = path.join(repoRoot, 'notes', 'bench-results');
// Credentials and hidden checks must not sit next to the agent's worktree.
export const resultsRoot = path.join(os.tmpdir(), 'lumen-bench-work');
export const worktreesRoot = path.join(os.tmpdir(), 'lumen-bench-worktrees');
export const reposRoot = path.join(os.tmpdir(), 'lumen-bench-repos');

export function campaignNotes(campaign) {
  return path.join(notesRoot, sanitize(campaign));
}
export function campaignResults(campaign) {
  return path.join(resultsRoot, sanitize(campaign));
}
export function statePath(campaign) {
  return path.join(campaignNotes(campaign), 'state.json');
}
export function runsPath(campaign) {
  return path.join(campaignNotes(campaign), 'runs.jsonl');
}
export function pausePath(campaign) {
  return path.join(campaignNotes(campaign), 'PAUSE.md');
}
export function resumePath(campaign) {
  return path.join(campaignNotes(campaign), 'RESUME.md');
}

export async function ensureDir(dir) {
  await mkdir(dir, { recursive: true });
}

export async function readJson(file, fallback = null) {
  try {
    return JSON.parse(await readFile(file, 'utf8'));
  } catch (error) {
    if (error.code === 'ENOENT') return fallback;
    throw error;
  }
}

export async function writeJson(file, value) {
  await ensureDir(path.dirname(file));
  const temporary = `${file}.${process.pid}.tmp`;
  await writeFile(temporary, `${JSON.stringify(value, null, 2)}\n`, 'utf8');
  try {
    await rename(temporary, file);
  } catch (error) {
    if (error.code !== 'EEXIST' && error.code !== 'EPERM') throw error;
    await rm(file, { force: true });
    await rename(temporary, file);
  }
}

function mergeBudget(defaults, existing = {}) {
  const out = {};
  for (const [provider, value] of Object.entries(defaults)) {
    out[provider] = { ...value, ...(existing[provider] ?? {}) };
  }
  return out;
}

export async function loadState(campaign, defaults) {
  const existing = await readJson(statePath(campaign), null);
  const now = new Date().toISOString();
  const state = {
    campaign,
    created: existing?.created ?? now,
    updated: now,
    base: { ...(defaults.base ?? {}), ...(existing?.base ?? {}) },
    budget: mergeBudget(defaults.budget ?? {}, existing?.budget),
    cells: existing?.cells ?? {},
    paused: existing?.paused ?? {},
    notes: existing?.notes ?? [],
  };
  if (!existing) await saveState(state);
  return state;
}

export async function saveState(state) {
  state.updated = new Date().toISOString();
  await writeJson(statePath(state.campaign), state);
}

export function sanitize(value) {
  return String(value ?? '')
    .trim()
    .replace(/[^A-Za-z0-9._-]+/g, '-')
    .replace(/^-+|-+$/g, '')
    .slice(0, 80);
}

export function cellId(cell) {
  return [
    cell.provider,
    cell.task,
    cell.model || 'local',
    cell.effort || 'default',
    cell.arm,
    `r${cell.rep}`,
  ].map(sanitize).join('|');
}

export function cellStatus(state, id) {
  return state.cells[id]?.status ?? 'pending';
}

export function markCell(state, id, patch) {
  state.cells[id] = { ...(state.cells[id] ?? {}), ...patch };
}

export async function recordRun(state, cell, row) {
  await ensureDir(campaignNotes(state.campaign));
  await appendFile(
    runsPath(state.campaign),
    `${JSON.stringify({ campaign: state.campaign, cell: cell.id, at: new Date().toISOString(), ...row })}\n`,
    'utf8',
  );
}

export function artifactDir(campaign, cell) {
  return path.join(campaignResults(campaign), sanitize(cell.provider), sanitize(cell.task), `${sanitize(cell.arm)}-r${cell.rep}`);
}

export function pauseProvider(state, provider, reason, next) {
  state.paused[provider] = { reason, at: new Date().toISOString(), next };
}

export function clearPause(state, provider) {
  delete state.paused[provider];
}

function counts(state) {
  const out = new Map();
  for (const cell of Object.values(state.cells)) {
    const key = cell.provider ?? 'unknown';
    const row = out.get(key) ?? { done: 0, failed: 0, timeout: 0, abandoned: 0, pending: 0 };
    row[cell.status] = (row[cell.status] ?? 0) + 1;
    out.set(key, row);
  }
  return [...out.entries()].sort(([a], [b]) => a.localeCompare(b));
}

export async function writeResume(state, extra = '') {
  const rows = counts(state)
    .map(([provider, row]) => {
      const budget = state.budget[provider];
      const used = budget ? `${budget.used}/${budget.maxRuns}` : '?';
      return `| ${provider} | ${used} | ${row.done ?? 0} | ${row.failed ?? 0} | ${row.timeout ?? 0} | ${state.paused[provider] ? 'PAUSED' : 'ok'} |`;
    })
    .join('\n');
  const paused = Object.entries(state.paused)
    .map(([provider, value]) => `- **${provider}**: ${value.reason} (${value.at}). Ripresa: \`${value.next ?? 'run.mjs --unpause ' + provider}\``)
    .join('\n');
  const text = `# RESUME — ${state.campaign}

Aggiornato: ${new Date().toISOString()}

| Provider | Budget usato | Done | Failed | Timeout | Stato |
| --- | ---: | ---: | ---: | ---: | --- |
${rows || '| — | — | — | — | — | — |'}

${paused ? `## In pausa\n\n${paused}\n` : ''}
## Come riprendere

\`\`\`sh
node tests/manual/bench/run.mjs --campaign ${state.campaign} --resume
\`\`\`

Le celle \`done\` non vengono mai rieseguite. Una cella interrotta è \`abandoned\`: il worktree viene ripristinato al SHA base e si usa una nuova ripetizione. Le celle di un provider in pausa restano ferme finché non si esegue \`--unpause <provider>\`.

${extra ? `${extra}\n` : ''}`;
  await writeFile(resumePath(state.campaign), text, 'utf8');
}

export async function writePause(state, provider, reason, command) {
  const text = `# PAUSA — ${provider}

Campagna: ${state.campaign}
Quando: ${new Date().toISOString()}
Motivo: ${reason}

Le altre campagne possono continuare. Per riprendere:

\`\`\`sh
node tests/manual/bench/run.mjs --campaign ${state.campaign} --unpause ${provider}
node tests/manual/bench/run.mjs --campaign ${state.campaign} --resume --provider ${provider}
\`\`\`

Prima di riprendere, verificare login, quota e modello. Il comando suggerito: \`${command ?? 'vedi RESUME.md'}\`.
`;
  await writeFile(pausePath(state.campaign), text, 'utf8');
}
