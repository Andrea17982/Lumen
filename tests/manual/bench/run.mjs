// Manual benchmark orchestrator for the efficiency plan. This is opt-in and
// never runs in CI. It never opens the live Lumen data dir: the Lumen arm works
// on a copy, the native arms on clean homes.
import { mkdir, readdir, readFile, rm, writeFile } from 'node:fs/promises';
import path from 'node:path';
import {
  DEFAULT_BUDGET,
  canRun,
  pauseReason,
  reserve,
} from './lib/quota.mjs';
import {
  artifactDir,
  campaignResults,
  cellId,
  loadState,
  markCell,
  pauseProvider,
  recordRun,
  sanitize,
  saveState,
  writePause,
  writeResume,
} from './lib/state.mjs';
import {
  ensureRepo,
  git,
  prepareWorktree,
  removeWorktree,
  runCommand,
} from './lib/exec.mjs';

const ROOT = path.resolve('.');
const TASKS_DIR = path.join(ROOT, 'notes', 'bench-tasks');
const REPOS_FILE = path.join(ROOT, 'tests', 'fixtures', 'bench', 'repos.json');

const MODELS = {
  claude: {
    model: 'claude-sonnet-5-5',
    nativeModel: 'claude-sonnet-5-5',
    lumenModel: 'sonnet',
    efforts: ['low'],
  },
  opencode: {
    model: 'opencode-go/deepseek-v4.1-flash',
    nativeModel: 'opencode-go/deepseek-v4.1-flash',
    lumenModel: 'opencode-go/deepseek-v4.1-flash',
    efforts: ['low'],
  },
  antigravity: {
    model: 'gemini-4-hydrogen',
    nativeModel: 'gemini-4-hydrogen',
    lumenModel: (effort) => `gemini-4-hydrogen-${effort || 'medium'}`,
    efforts: ['low'],
  },
  codex: {
    model: 'gpt-6.2-sol',
    nativeModel: 'gpt-6.2-sol',
    lumenModel: 'gpt-6.2-sol',
    efforts: ['low'],
  },
  ollama: { model: '', nativeModel: '', lumenModel: '', efforts: [''] },
};
const STAGE_A = new Set(['N1', 'N2', 'N3', 'N4']);
const STAGE_B = new Set(['N2', 'N3']);
const REPEATS_A = { claude: 1, default: 2 };
const REPEATS_B = { default: 3 };

function parseArgs(argv) {
  const out = { campaign: 'wp0', stage: 'a', reps: null, limit: 0 };
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    const next = () => argv[++i];
    if (arg === '--campaign') out.campaign = next();
    else if (arg === '--stage') out.stage = next();
    else if (arg === '--provider') out.provider = next();
    else if (arg === '--task') out.task = next();
    else if (arg === '--rep') out.rep = Number(next());
    else if (arg === '--arm') out.arm = next();
    else if (arg === '--limit') out.limit = Number(next());
    else if (arg === '--resume') out.resume = true;
    else if (arg === '--retry-failed') out.retryFailed = true;
    else if (arg === '--dry-run') out.dryRun = true;
    else if (arg === '--yes') out.yes = true;
    else if (arg === '--unpause') out.unpause = next();
    else if (arg === '--help' || arg === '-h') out.help = true;
    else throw new Error(`Unknown argument: ${arg}`);
  }
  return out;
}

function help() {
  console.log(`Usage: node tests/manual/bench/run.mjs [options]

  --campaign <id>     campaign name (default wp0)
  --stage a|b         screening (a) or confirmation (b)
  --provider <id>     claude | opencode | antigravity | codex | ollama
  --task <id>         one task id
  --arm <id>          N | L0 | L0-G | L1...
  --rep <n>           one repetition
  --limit <n>         stop after n cells
  --resume            skip done cells, respect pauses
  --retry-failed      also retry failed/timeout cells (default: skip them)
  --unpause <id>      clear a provider pause and exit
  --dry-run           print the plan and the budget, run nothing
  --yes               required for a real run (everything else is dry-run)
`);
}

async function loadRepos() {
  const manifest = JSON.parse(await readFile(REPOS_FILE, 'utf8'));
  return manifest.repos;
}

async function loadTasks(repos) {
  const names = await readdir(TASKS_DIR).catch(() => []);
  const tasks = [];
  for (const name of names.filter((n) => n.endsWith('.json'))) {
    const task = JSON.parse(await readFile(path.join(TASKS_DIR, name), 'utf8'));
    if (!repos.some((r) => r.id === task.repo)) {
      console.warn(`skip ${name}: repo ${task.repo} is not in repos.json`);
      continue;
    }
    tasks.push(task);
  }
  return tasks;
}

function armsFor(provider) {
  return provider === 'ollama' ? ['L0', 'L0-G'] : ['N', 'L0', 'L0-G'];
}

function repsFor(stage, provider) {
  const table = stage === 'b' ? REPEATS_B : REPEATS_A;
  return table[provider] ?? table.default;
}

function effortsFor(stage, provider) {
  if (provider === 'ollama') return [''];
  return stage === 'b' ? ['low', 'high'] : MODELS[provider]?.efforts ?? ['low'];
}

function buildCells({ state, repos, tasks, stage, provider, taskId, arm, rep, retryFailed }) {
  const categories = stage === 'b' ? STAGE_B : STAGE_A;
  const providers = !provider || provider === 'all' ? Object.keys(DEFAULT_BUDGET) : [provider];
  const cells = [];
  for (const p of providers) {
    const config = MODELS[p];
    if (!config) continue;
    const budget = state.budget[p];
    if (!budget) continue;
    let used = 0;
    for (const task of tasks) {
      if (!categories.has(task.category)) continue;
      if (taskId && task.id !== taskId) continue;
      for (const a of armsFor(p)) {
        if (arm && a !== arm) continue;
        for (let r = 1; r <= repsFor(stage, p); r++) {
          if (rep && r !== rep) continue;
          for (const effort of effortsFor(stage, p)) {
            if (budget.used + used >= budget.maxRuns) break;
            const cell = {
              provider: p,
              task: task.id,
              taskDefinition: task,
              model: config.model,
              nativeModel: config.nativeModel,
              lumenModel:
                typeof config.lumenModel === 'function' ? config.lumenModel(effort) : config.lumenModel,
              effort,
              arm: a,
              rep: r,
            };
            cell.id = cellId(cell);
            const previous = state.cells[cell.id]?.status;
            if (previous === 'done') continue;
            if (!retryFailed && (previous === 'failed' || previous === 'timeout' || previous === 'abandoned')) {
              continue;
            }
            cells.push(cell);
            used += 1;
          }
        }
      }
    }
  }
  return cells;
}

async function writeArtifacts(dir, { task, result, checks, diff }) {
  await mkdir(dir, { recursive: true });
  await writeFile(path.join(dir, 'prompt.txt'), `${task.prompt}\n`, 'utf8');
  await writeFile(path.join(dir, 'result.json'), `${JSON.stringify(result, null, 2)}\n`, 'utf8');
  await writeFile(path.join(dir, 'stdout.txt'), result.stdout ?? '', 'utf8');
  await writeFile(path.join(dir, 'stderr.txt'), result.stderr ?? '', 'utf8');
  await writeFile(path.join(dir, 'checks.json'), `${JSON.stringify(checks, null, 2)}\n`, 'utf8');
  if (diff) await writeFile(path.join(dir, 'diff.patch'), diff, 'utf8');
}

async function shell(command, { cwd, timeoutMs = 900_000 } = {}) {
  if (process.platform === 'win32') {
    return runCommand('cmd.exe', ['/d', '/s', '/c', command], {
      cwd,
      timeoutMs,
      maxCapture: 16 * 1024 * 1024,
    });
  }
  return runCommand('bash', ['-lc', command], {
    cwd,
    timeoutMs,
    maxCapture: 16 * 1024 * 1024,
  });
}

async function applySetup(task, worktree) {
  for (const step of task.setup ?? []) {
    if (step.kind === 'replace') {
      const file = path.join(worktree, step.file);
      const before = await readFile(file, 'utf8');
      const occurrences = before.split(step.from).length - 1;
      if (!occurrences) throw new Error(`setup replace did not find its text in ${step.file}`);
      await writeFile(file, before.split(step.from).join(step.to), 'utf8');
    } else if (step.kind === 'command') {
      const r = await shell(step.command, {
        cwd: worktree,
        timeoutMs: (step.timeoutSeconds ?? 900) * 1000,
      });
      if (r.code !== 0) throw new Error(`setup command failed: ${step.command}`);
    } else if (step.kind === 'generateLog') {
      const r = await shell(step.command, {
        cwd: worktree,
        timeoutMs: (step.timeoutSeconds ?? 900) * 1000,
      });
      const noise = Array.from(
        { length: step.noiseLines ?? 2000 },
        (_, i) => `[build] step ${i + 1}: compiling module ${i % 97} (cached)`,
      ).join('\n');
      const body = `${noise}\n${r.stdout}\n${r.stderr}\n${noise}\n`;
      await writeFile(path.join(worktree, step.file ?? 'bench-task.log'), body, 'utf8');
    } else {
      throw new Error(`unknown setup step ${step.kind}`);
    }
  }
}

async function gitGrep(worktree, pattern) {
  const expr = pattern.length > 100 ? pattern : pattern;
  const r = await git(worktree, [
    'grep',
    '-n',
    '--untracked',
    '-e',
    expr,
    '--',
    '.',
    ':(exclude)target',
    ':(exclude)node_modules',
    ':(exclude)dist',
  ]).catch((error) => ({ code: 1, stdout: '', stderr: String(error) }));
  return { found: r.code === 0, output: r.stdout ?? '' };
}

async function verify(task, result, worktree) {
  const checks = [];
  let ok = !result.timedOut && result.exitCode === 0 && (result.errors?.length ?? 0) === 0;
  for (const check of task.checks ?? []) {
    if (check.kind === 'command') {
      const r = await shell(check.command, {
        cwd: worktree,
        timeoutMs: (check.timeoutSeconds ?? 900) * 1000,
      });
      const pass = r.code === 0;
      checks.push({ kind: 'command', command: check.command, pass, code: r.code, output: (r.stdout + r.stderr).slice(-4000) });
      ok &&= pass;
    } else if (check.kind === 'absent' || check.kind === 'present') {
      const r = await gitGrep(worktree, check.pattern);
      const pass = check.kind === 'absent' ? !r.found : r.found;
      checks.push({ kind: check.kind, pattern: check.pattern, pass, matches: r.output.slice(0, 2000) });
      ok &&= pass;
    } else if (check.kind === 'answerAllOf' || check.kind === 'answerNoneOf') {
      const matches = check.patterns.map((p) => new RegExp(p, 'i').test(result.finalText ?? ''));
      const pass = check.kind === 'answerAllOf' ? matches.every(Boolean) : !matches.some(Boolean);
      checks.push({ kind: check.kind, patterns: check.patterns, matches, pass });
      ok &&= pass;
    } else {
      checks.push({ kind: check.kind, pass: false, error: 'unknown check' });
      ok = false;
    }
  }
  return { ok, checks };
}

async function runNative(cell, { worktree }) {
  const module = await import(`./native/${cell.provider}.mjs`);
  return module.runNative({
    campaign: cell.campaign,
    task: cell.taskDefinition,
    worktree,
    model: cell.nativeModel,
    effort: cell.effort,
    logDir: cell.artifacts,
  });
}

async function runLumenArm(cell, { worktree }) {
  const module = await import('./lumen/run.mjs');
  return module.runLumen({
    campaign: cell.campaign,
    task: cell.taskDefinition,
    worktree,
    provider: cell.provider,
    model: cell.lumenModel,
    effort: cell.provider === 'antigravity' ? '' : cell.effort,
    arm: cell.arm,
    repoContext: cell.arm !== 'L0-G',
    logDir: cell.artifacts,
  });
}

function tokenRow(result) {
  const input = Number(result.usage?.input ?? 0);
  const cacheRead = Number(result.usage?.cacheRead ?? 0);
  const cacheWrite = Number(result.usage?.cacheWrite ?? 0);
  const output = Number(result.usage?.output ?? 0);
  if (!input && !cacheRead && !cacheWrite && !output) return null;
  return {
    input_uncached:
      result.usage?.uncached ?? Math.max(0, input - cacheRead - cacheWrite),
    cache_read: cacheRead,
    cache_write: cacheWrite,
    output,
    input_total: input,
  };
}

async function main() {
  const args = parseArgs(process.argv.slice(2));
  if (args.help) {
    help();
    return;
  }
  const state = await loadState(args.campaign, {
    base: { lumenSha: (await git(ROOT, ['rev-parse', 'HEAD'])).stdout.trim() },
    budget: DEFAULT_BUDGET,
  });
  if (args.unpause) {
    delete state.paused[args.unpause];
    if (state.budget[args.unpause]?.pausedQuota) state.budget[args.unpause].pausedQuota = false;
    await saveState(state);
    await writeResume(state, `Provider ${args.unpause} riabilitato.`);
    console.log(`Unpaused ${args.unpause}`);
    return;
  }
  const repos = await loadRepos();
  const tasks = await loadTasks(repos);
  if (!tasks.length) throw new Error(`No task definitions in ${TASKS_DIR}`);
  const cells = buildCells({
    state,
    repos,
    tasks,
    stage: args.stage,
    provider: args.provider,
    taskId: args.task,
    arm: args.arm,
    rep: args.rep,
    retryFailed: args.retryFailed,
  });
  if (args.dryRun || !args.yes) {
    const byProvider = new Map();
    for (const cell of cells) {
      const row = byProvider.get(cell.provider) ?? { cells: 0, tasks: new Set(), arms: new Set() };
      row.cells += 1;
      row.tasks.add(cell.task);
      row.arms.add(cell.arm);
      byProvider.set(cell.provider, row);
    }
    console.log(`Campaign ${args.campaign}, stage ${args.stage}`);
    console.log('Provider | Cells | Budget used | Tasks | Arms');
    for (const [provider, row] of [...byProvider.entries()].sort()) {
      const budget = state.budget[provider];
      console.log(
        `${provider} | ${row.cells} | ${budget.used}/${budget.maxRuns} | ${row.tasks.size} | ${[...row.arms].join(',')}`,
      );
    }
    const total = [...byProvider.values()].reduce((n, row) => n + row.cells, 0);
    console.log(`Total cells: ${total}`);
    if (!args.yes) console.log('Dry run: pass --yes to run.');
    return;
  }

  // A shared Cargo target dir keeps Lumen's multi-worktree runs from rebuilding
  // the same dependencies for every cell.
  process.env.CARGO_TARGET_DIR = path.join(campaignResults(args.campaign), 'target');
  await mkdir(process.env.CARGO_TARGET_DIR, { recursive: true });
  await mkdir(path.join(campaignResults(args.campaign), 'homes'), { recursive: true });
  await writeResume(state);

  let executed = 0;
  for (const cell of cells) {
    if (args.limit && executed >= args.limit) break;
    const allowed = canRun(state, cell.provider);
    if (!allowed.ok) {
      console.log(`skip ${cell.id}: ${allowed.reason}`);
      continue;
    }
    const repo = repos.find((r) => r.id === cell.taskDefinition.repo);
    const repoDir = await ensureRepo(repo, path.join(ROOT, 'test-results', 'bench-repos'));
    const baseSha = cell.taskDefinition.baseSha || repo.sha;
    const worktree = path.join(
      ROOT,
      'test-results',
      'bench-worktrees',
      sanitize(args.campaign),
      `${sanitize(cell.task)}-${sanitize(cell.arm)}-r${cell.rep}`,
    );
    cell.campaign = args.campaign;
    cell.artifacts = artifactDir(args.campaign, cell);
    await mkdir(cell.artifacts, { recursive: true });
    await prepareWorktree({ repoDir, sha: baseSha, target: worktree });
    await applySetup(cell.taskDefinition, worktree);
    reserve(state, cell.provider);
    await saveState(state);
    const started = Date.now();
    let result;
    try {
      result =
        cell.arm === 'N'
          ? await runNative(cell, { worktree })
          : await runLumenArm(cell, { worktree });
    } catch (error) {
      result = {
        finalText: '',
        usage: {},
        errors: [String(error.message ?? error)],
        exitCode: 1,
        timedOut: false,
        wallMs: Date.now() - started,
        stdout: '',
        stderr: '',
      };
    }
    const checks = await verify(cell.taskDefinition, result, worktree);
    const diff = (await runCommand('git', ['diff', '--binary'], { cwd: worktree, timeoutMs: 60_000 })).stdout;
    const row = {
      provider: cell.provider,
      model: cell.model,
      effort: cell.effort,
      arm: cell.arm,
      task: cell.task,
      rep: cell.rep,
      success: checks.ok,
      tokens: tokenRow(result),
      tool_calls: result.toolCalls ?? 0,
      tool_result_bytes: null,
      round_trips: result.assistantMessages ?? 0,
      wall_ms: result.wallMs ?? Date.now() - started,
      quota_before: result.quota?.before ?? null,
      quota_after: result.quota?.after ?? null,
      graph_calls: (result.toolNames ?? []).filter((n) => /lumen_graph|mcp__lumen_graph/.test(n)).length,
      errors: result.errors ?? [],
      checks: checks.checks,
      artifact: cell.artifacts,
      git_sha: baseSha,
    };
    await writeArtifacts(cell.artifacts, { task: cell.taskDefinition, result, checks: checks.checks, diff });
    await recordRun(state, cell, row);
    markCell(state, cell.id, {
      status: result.timedOut ? 'timeout' : checks.ok ? 'done' : 'failed',
      provider: cell.provider,
      attempts: (state.cells[cell.id]?.attempts ?? 0) + 1,
      success: checks.ok,
      artifact: cell.artifacts,
      wallMs: row.wall_ms,
      errors: row.errors,
    });
    const reason = pauseReason({
      text: [...(result.errors ?? []), ...(Array.isArray(result.quota) ? result.quota : [])].join('\n'),
      stderr: result.stderr,
      exitCode: result.exitCode,
    });
    if (reason) {
      pauseProvider(state, cell.provider, `${reason.kind}: ${reason.text}`, `run.mjs --unpause ${cell.provider}`);
      await writePause(state, cell.provider, `${reason.kind}: ${reason.text}`, 'verifica login e quota');
    }
    await saveState(state);
    await writeResume(state);
    await removeWorktree(repoDir, worktree).catch((error) => {
      console.warn(`worktree cleanup deferred for ${worktree}: ${error.message ?? error}`);
    });
    executed += 1;
    console.log(
      `${cell.id} -> ${checks.ok ? 'ok' : 'fail'} (${row.tokens ? `${row.tokens.input_uncached}+${row.tokens.cache_read} in, ${row.tokens.output} out` : 'usage unavailable'}, ${row.wall_ms} ms)`,
    );
    if (reason) {
      console.log(`paused ${cell.provider}: ${reason.kind}`);
    }
  }
  await writeResume(state);
  console.log(`Executed ${executed} cells. State: notes/bench-results/${args.campaign}/state.json`);
}

await main();
