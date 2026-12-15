// Round 4: one external tool per arm, wired into the cell's worktree only. The bench homes
// hold a sign-in and nothing else (homes.mjs refuses settings there), so each tool is
// registered with the project-level files its agent reads, and the tools themselves live in
// a bench folder outside the repository (`LUMEN_BENCH_TOOLS`).
import { createHash } from 'node:crypto';
import { appendFile, copyFile, mkdir, readFile, rm, utimes, writeFile } from 'node:fs/promises';
import { benchHomes as benchHomesDir } from './homes.mjs';
import os from 'node:os';
import path from 'node:path';
import { pathExists, runCommand } from './exec.mjs';

/** Arms that run Lumen (L0) plus one external tool. */
export const FEATURE_ARMS = ['RTK', 'CM', 'GR', 'NV', 'I1', 'I2'];

export function benchTools() {
  return process.env.LUMEN_BENCH_TOOLS ?? path.join(process.env.LOCALAPPDATA ?? os.homedir(), 'lumen-bench', 'tools');
}

// Files the arm adds: kept out of `git status`, the hidden checks and the diff artifact.
// `info/exclude` is shared by every worktree of the repository, so the entries go to a file in
// this worktree's own git dir, named by its per-worktree `core.excludesFile`.
async function exclude(worktree, entries) {
  const git = async (args) => {
    const r = await runCommand('git', args, { cwd: worktree, timeoutMs: 30_000 });
    if (r.code !== 0) throw new Error(`git ${args.join(' ')} failed in the cell worktree: ${r.stderr}`);
    return r.stdout.trim();
  };
  const gitDir = path.resolve(worktree, await git(['rev-parse', '--git-dir']));
  const common = path.resolve(worktree, await git(['rev-parse', '--git-common-dir']));
  if (gitDir === common) throw new Error('The cell must run in a linked worktree, not the main checkout.');
  await git(['config', 'extensions.worktreeConfig', 'true']);
  const file = path.join(gitDir, 'bench-exclude');
  await appendFile(file, `${entries.join('\n')}\n`, 'utf8');
  await git(['config', '--worktree', 'core.excludesFile', file.replaceAll('\\', '/')]);
}

async function json(file, value) {
  await mkdir(path.dirname(file), { recursive: true });
  await writeFile(file, `${JSON.stringify(value, null, 2)}\n`, 'utf8');
}

// A project's own .mcp.json (a task's setup may declare servers) keeps its servers; the arm adds its own.
async function addMcpServers(worktree, servers) {
  const file = path.join(worktree, '.mcp.json');
  const current = (await pathExists(file)) ? JSON.parse(await readFile(file, 'utf8')) : {};
  await json(file, { ...current, mcpServers: { ...(current.mcpServers ?? {}), ...servers } });
}

const preToolBash =(command) => ({
  hooks: { PreToolUse: [{ matcher: 'Bash', hooks: [{ type: 'command', command }] }] },
});

// RTK 1.3.0, OSS edition (Apache-2.0, no proxy): only the shell compressor. Claude reads the
// hook from `.claude/settings.local.json` (the repository tracks its own settings.json),
// which applies in Autopilot only: Read only and File edits run with --restricted. Codex
// reads `.codex/hooks.json`; OpenCode loads `.opencode/plugins/rtk.ts`.
async function rtk({ provider, worktree, artifacts }) {
  let cleanup = async () => {};
  const bin = path.join(benchTools(), 'rtk', 'bin');
  if (!(await pathExists(path.join(bin, process.platform === 'win32' ? 'rtk.exe' : 'rtk')))) {
    throw new Error(`RTK is not installed in ${bin}`);
  }
  if (provider === 'claude') {
    await json(path.join(worktree, '.claude', 'settings.local.json'), preToolBash('rtk hook claude'));
  } else if (provider === 'codex') {
    // Codex runs project hooks only in a trusted project, and any non-managed hook only after
    // its exact definition was trusted (`/hooks`), so a headless cell skips the project file.
    // The user hook in the bench home is written for this cell and removed after it; the owner
    // trusts that one definition once in the bench home.
    const home = path.join(benchHomesDir(), 'codex');
    await json(path.join(home, 'hooks.json'), preToolBash('rtk hook codex'));
    cleanup = () => rm(path.join(home, 'hooks.json'), { force: true });
  } else if (provider === 'opencode') {
    const plugin = path.join(benchTools(), 'rtk', 'opencode', 'rtk.ts');
    if (!(await pathExists(plugin))) throw new Error(`RTK's OpenCode plugin is missing: ${plugin}`);
    await mkdir(path.join(worktree, '.opencode', 'plugins'), { recursive: true });
    await copyFile(plugin, path.join(worktree, '.opencode', 'plugins', 'rtk.ts'));
  } else if (provider === 'antigravity') {
    // `rtk init --agent antigravity` writes a project plugin (.agents/plugins/rtk: a PreToolUse
    // hook on run_command and a rules file) and nothing outside the worktree (checked 15/12/2026).
    const r = await runCommand(path.join(bin, process.platform === 'win32' ? 'rtk.exe' : 'rtk'), ['init', '--agent', 'antigravity'], {
      cwd: worktree,
      env: { ...process.env, RTK_TELEMETRY_DISABLED: '1' },
      timeoutMs: 60_000,
    });
    if (r.code !== 0 || !(await pathExists(path.join(worktree, '.agents', 'plugins', 'rtk', 'hooks.json')))) {
      throw new Error(`rtk init --agent antigravity failed: ${(r.stderr || r.stdout).slice(-1000)}`);
    }
  } else {
    throw new Error(`RTK arm is not defined for ${provider}`);
  }
  await exclude(worktree, ['.claude/settings.local.json', '.codex/', '.opencode/', '.agents/', 'rtk/', '.rtk/']);
  return {
    cleanup,
    env: {
      PATH: `${bin}${path.delimiter}${process.env.PATH}`,
      // Per-cell history: `rtk gain` on it gives the bytes RTK removed in this cell.
      RTK_DB_PATH: path.join(artifacts, 'rtk-history.db'),
      RTK_TELEMETRY_DISABLED: '1',
    },
  };
}

const slash = (p) => p.split(path.sep).join('/');

// context-mode 2.2.12 (ELv2, measured only, never shipped): its hooks and MCP server, as its
// own per-agent hook files declare them, with absolute paths. It needs Node >= 24.15, so a
// portable Node lives in the tools folder and leads PATH. Its databases go to the cell's
// artifacts (`CONTEXT_MODE_DATA_DIR`), never to `~/.context-mode`.
async function contextMode({ provider, worktree, artifacts }) {
  const root = path.join(benchTools(), 'context-mode', 'node_modules', 'context-mode');
  const nodeDir = path.join(benchTools(), 'node', 'node-v24.24.0-win-x64');
  const node = path.join(nodeDir, process.platform === 'win32' ? 'node.exe' : 'node');
  for (const need of [path.join(root, 'hook.mjs'), node]) {
    if (!(await pathExists(need))) throw new Error(`context-mode arm needs ${need}`);
  }
  const hook = (agent) => `"${slash(node)}" "${slash(path.join(root, 'hook.mjs'))}" --agent ${agent}`;
  const server = (agent) => [slash(node), [slash(path.join(root, 'cli.mjs')), 'server', '--agent', agent]];
  const hooksOf = async (file, agent) => {
    const declared = JSON.parse(await readFile(path.join(root, 'hooks', file), 'utf8')).hooks;
    for (const groups of Object.values(declared)) {
      for (const group of groups) for (const h of group.hooks) h.command = hook(agent);
    }
    return declared;
  };
  if (provider === 'claude') {
    const [command, args] = server('claude-code');
    await json(path.join(worktree, '.claude', 'settings.local.json'), {
      enableAllProjectMcpServers: true,
      hooks: await hooksOf('claude-code.json', 'claude-code'),
    });
    await addMcpServers(worktree, { 'context-mode': { command, args } });
  } else if (provider === 'codex') {
    const [command, args] = server('codex');
    await json(path.join(worktree, '.codex', 'hooks.json'), { hooks: await hooksOf('codex.json', 'codex') });
    const toml = `[mcp_servers.context_mode]\ncommand = ${JSON.stringify(command)}\nargs = ${JSON.stringify(args)}\n`;
    await mkdir(path.join(worktree, '.codex'), { recursive: true });
    await writeFile(path.join(worktree, '.codex', 'config.toml'), toml, 'utf8');
  } else if (provider === 'opencode') {
    const [command, args] = server('opencode');
    await json(path.join(worktree, 'opencode.json'), {
      $schema: 'https://opencode.ai/config.json',
      plugin: [`file:///${slash(path.join(root, 'opencode', 'plugin.js'))}`],
      mcp: { 'context-mode': { type: 'local', command: [command, ...args], enabled: true } },
    });
  } else {
    throw new Error(`context-mode arm is not defined for ${provider}`);
  }
  await exclude(worktree, ['.claude/settings.local.json', '.mcp.json', '.codex/', 'opencode.json']);
  const data = path.join(artifacts, 'context-mode');
  await mkdir(data, { recursive: true });
  return { env: { PATH: `${nodeDir}${path.delimiter}${process.env.PATH}`, CONTEXT_MODE_DATA_DIR: data } };
}

// Memory tasks (N9, N13). `task.memory` holds dated facts: `notes` (the project's LUMEN.md
// memory) and `preferences` (the user's confirmed global memory, `shared/MEMORY.md` in the
// data dir), each padded with dated distractors to a fixed size, plus the project `files`.
// Every arm gets the files. L0 gets the facts the way Lumen keeps them; GR gets them as
// Graphiti episodes behind a `memory` MCP server, and a LUMEN.md with the instructions only.
function distractors(subject, size, seed) {
  const lines = [];
  let length = 0;
  for (let index = 0; length < size; index++) {
    const key = (((index + seed) * 2654435761) >>> 0).toString(36);
    const line = `- ${subject} ${key}: catalog specimen ${index}, terracotta variant; retain the archived stencil and cabinet inventory. _(2025-02-01)_`;
    lines.push(line);
    length += line.length + 1;
  }
  return lines;
}

const dated = (facts) => facts.map((f) => `- ${f.fact} _(${f.date})_`);

function memoryText(memory) {
  const notes = [...dated(memory.notes ?? []), ...distractors('Museum rotation', memory.padNotes ?? 0, 701)];
  const preferences = [...dated(memory.preferences ?? []), ...distractors('Printmaking collection', memory.padPreferences ?? 0, 1301)];
  return { notes, preferences };
}

async function seedFiles(worktree, memory) {
  for (const [file, content] of Object.entries(memory.files ?? {})) {
    const target = path.join(worktree, file);
    await mkdir(path.dirname(target), { recursive: true });
    await writeFile(target, content, 'utf8');
    if (memory.fileTime) await utimes(target, new Date(memory.fileTime), new Date(memory.fileTime));
  }
}

async function seedLumenMemory({ task, worktree }) {
  const memory = task.memory;
  await seedFiles(worktree, memory);
  const { notes, preferences } = memoryText(memory);
  const header = `# Project instructions\n\n${memory.instructions ?? ''}\n`;
  await writeFile(path.join(worktree, 'LUMEN.md'), `${header}\n## Lumen memory\n${notes.join('\n')}\n`, 'utf8');
  return { env: {}, sharedMemory: `# Lumen global memory\n${preferences.join('\n')}\n` };
}

// Graphiti 0.32 with FalkorDB (Docker, 127.0.0.1:6379) and OpenCode Go as LLM and embedder.
// The same corpus is ingested once per task (the group name is its hash) and the ingestion's
// own token use is recorded next to the cells: a native version would pay it on every write.
async function graphiti({ task, worktree, artifacts }) {
  const memory = task.memory;
  if (!memory) throw new Error(`GR arm needs a memory task; ${task.id} has none`);
  const root = path.join(benchTools(), 'graphiti');
  const python = path.join(root, '.venv', process.platform === 'win32' ? 'Scripts/python.exe' : 'bin/python');
  const script = path.join(root, 'bench_graphiti.py');
  await seedFiles(worktree, memory);
  const { notes, preferences } = memoryText(memory);
  const episodes = [];
  for (const f of memory.notes ?? []) episodes.push({ text: f.fact, time: `${f.date}T12:00:00+00:00`, source: 'project notes' });
  for (const f of memory.preferences ?? []) episodes.push({ text: f.fact, time: `${f.date}T12:00:00+00:00`, source: "user's confirmed preference" });
  // Distractors in chunks of about 4 KB, as a note file would be ingested.
  for (const [source, lines] of [['project notes', notes.slice((memory.notes ?? []).length)], ["user's confirmed preference", preferences.slice((memory.preferences ?? []).length)]]) {
    for (let i = 0; i < lines.length; ) {
      let chunk = '';
      while (i < lines.length && chunk.length + lines[i].length < 4096) chunk += `${lines[i++]}\n`;
      episodes.push({ text: chunk, time: '2025-02-01T12:00:00+00:00', source });
    }
  }
  const group = `bench_${createHash('sha256').update(JSON.stringify(episodes)).digest('hex').slice(0, 16)}`;
  const cache = path.join(root, 'groups', `${group}.json`);
  if (!(await pathExists(cache))) {
    await mkdir(path.dirname(cache), { recursive: true });
    const input = path.join(root, 'groups', `${group}.episodes.json`);
    await writeFile(input, JSON.stringify(episodes), 'utf8');
    const r = await runCommand(python, ['-I', script, 'ingest', group, input, cache], { cwd: root, timeoutMs: 3 * 3600_000 });
    if (r.code !== 0) throw new Error(`Graphiti ingestion failed: ${(r.stderr || r.stdout).slice(-2000)}`);
  }
  await copyFile(cache, path.join(artifacts, 'graphiti-ingestion.json'));
  await writeFile(path.join(worktree, 'LUMEN.md'), `# Project instructions\n\n${memory.instructions ?? ''}\nThe project's notes and the user's confirmed preferences are in the \`memory\` MCP server (search_memory).\n`, 'utf8');
  await addMcpServers(worktree, { memory: { command: python, args: ['-I', script, 'serve', group], cwd: root } });
  await exclude(worktree, ['.mcp.json']);
  return { env: {}, sharedMemory: null };
}

// Macrotask 5, native facts with a validity window (instead of Graphiti): the memory writer
// records that a fact replaces an older one (`replaces`, the index of the older fact in the same
// list), so the prompt carries only facts still valid; and a fact naming a project file whose
// file changed after the fact's date is shown with its validity end. No LLM, no extra service.
async function seedValidMemory({ task, worktree }) {
  const memory = task.memory;
  await seedFiles(worktree, memory);
  const current = (facts) => {
    const replaced = new Set(facts.map((f) => f.replaces).filter((i) => Number.isInteger(i)));
    return facts.filter((_, i) => !replaced.has(i));
  };
  const fileTime = memory.fileTime ? Date.parse(memory.fileTime) : null;
  const line = (f) => {
    const file = f.fact.match(/`([^`]+\.[a-z0-9]+)`/i)?.[1];
    if (file && fileTime && fileTime > Date.parse(f.date) && (memory.files ?? {})[file] !== undefined) {
      return `- ${f.fact} _(${f.date}, valid until ${memory.fileTime.slice(0, 10)}: ${file} changed since, read it)_`;
    }
    return `- ${f.fact} _(${f.date})_`;
  };
  const notes = [...current(memory.notes ?? []).map(line), ...distractors('Museum rotation', memory.padNotes ?? 0, 701)];
  const preferences = [...current(memory.preferences ?? []).map(line), ...distractors('Printmaking collection', memory.padPreferences ?? 0, 1301)];
  const header = `# Project instructions\n\n${memory.instructions ?? ''}\nLumen keeps only facts that are still valid; replaced facts are in its history.\n`;
  await writeFile(path.join(worktree, 'LUMEN.md'), `${header}\n## Lumen memory\n${notes.join('\n')}\n`, 'utf8');
  return { env: {}, sharedMemory: `# Lumen global memory\n${preferences.join('\n')}\n` };
}

// Macrotask 5, context-mode's two ideas as native OpenCode plugins (bench prototypes in
// notes/bench-tools/m5): I1 keeps large tool results out of the context, I2 hands the user's
// requests and the changed files to the compaction summary.
async function openCodePlugin({ provider, worktree, file }) {
  if (provider !== 'opencode') throw new Error(`${file} is an OpenCode plugin; no ${provider} equivalent is verified`);
  const source = path.resolve('notes', 'bench-tools', 'm5', file);
  if (!(await pathExists(source))) throw new Error(`Missing bench plugin ${source}`);
  await mkdir(path.join(worktree, '.opencode', 'plugins'), { recursive: true });
  await copyFile(source, path.join(worktree, '.opencode', 'plugins', file));
  await exclude(worktree, ['.opencode/', '.lumen-bench/']);
  return { env: {} };
}

/** Wires the arm's tool into the worktree; returns the environment the daemon needs. */
export async function applyFeature({ arm, task, provider, worktree, artifacts }) {
  if (arm === 'GR') return graphiti({ task, worktree, artifacts });
  if (arm === 'NV') {
    if (!task.memory) throw new Error(`NV arm needs a memory task; ${task.id} has none`);
    return seedValidMemory({ task, worktree });
  }
  const memory = task.memory ? await seedLumenMemory({ task, worktree }) : { env: {}, sharedMemory: null };
  if (arm === 'I1') return { ...memory, ...(await openCodePlugin({ provider, worktree, file: 'lumen-bigread.ts' })) };
  if (arm === 'I2') return { ...memory, ...(await openCodePlugin({ provider, worktree, file: 'lumen-compact.ts' })) };
  if (arm === 'RTK') return { ...memory, ...(await rtk({ provider, worktree, artifacts })) };
  if (arm === 'CM') return { ...memory, ...(await contextMode({ provider, worktree, artifacts })) };
  return memory;
}

/** What the arm's tool recorded in the cell, for the run row. */
export async function featureReport({ arm, artifacts }) {
  if (arm !== 'RTK') return null;
  const db = path.join(artifacts, 'rtk-history.db');
  if (!(await pathExists(db))) return { rewrites: 0 };
  const bin = path.join(benchTools(), 'rtk', 'bin', process.platform === 'win32' ? 'rtk.exe' : 'rtk');
  const r = await runCommand(bin, ['gain', '--format', 'json'], {
    env: { ...process.env, RTK_DB_PATH: db, RTK_TELEMETRY_DISABLED: '1' },
    timeoutMs: 30_000,
  });
  try {
    return JSON.parse(r.stdout);
  } catch {
    return { raw: (r.stdout || r.stderr).slice(0, 2000) };
  }
}
