// Manual benchmark orchestrator for the efficiency plan. This is opt-in and
// never runs in CI. It never opens the live Lumen data dir: the Lumen arm works
// on a copy, the native arms on clean homes.
import { cp, mkdir, readdir, readFile, rm, writeFile } from 'node:fs/promises';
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
  reposRoot,
  sanitize,
  saveState,
  worktreesRoot,
  writePause,
  writeResume,
} from './lib/state.mjs';
import {
  baseEnv,
  ensureRepo,
  git,
  prepareWorktree,
  removeWorktree,
  runCommand,
} from './lib/exec.mjs';
import { FEATURE_ARMS, applyFeature, featureReport } from './lib/features.mjs';

const ROOT = path.resolve('.');
const TASKS_DIR = path.join(ROOT, 'notes', 'bench-tasks');
const REPOS_FILE = path.join(ROOT, 'tests', 'fixtures', 'bench', 'repos.json');

const MODELS = {
  claude: {
    model: 'claude-sonnet-5-5',
    nativeModel: 'claude-sonnet-5-5',
    lumenModel: 'sonnet',
    efforts: ['high'],
  },
  opencode: {
    model: 'opencode-go/deepseek-v4.1-flash',
    nativeModel: 'opencode-go/deepseek-v4.1-flash',
    lumenModel: 'opencode-go/deepseek-v4.1-flash',
    efforts: ['max'],
  },
  antigravity: {
    model: 'gemini-4-hydrogen',
    nativeModel: 'gemini-4-hydrogen',
    lumenModel: (effort) => `gemini-4-hydrogen-${effort || 'medium'}`,
    efforts: ['xhigh'],
  },
  codex: {
    model: 'gpt-6.2-sol',
    nativeModel: 'gpt-6.2-sol',
    lumenModel: 'gpt-6.2-sol',
    efforts: ['high'],
  },
  ollama: { model: '', nativeModel: '', lumenModel: '', efforts: [''] },
};
const STAGE_A = new Set(['N1', 'N2', 'N3', 'N4', 'N5', 'N6']);
const STAGE_B = new Set(['N2', 'N3']);
const REPEATS_A = { claude: 1, default: 2 };
const REPEATS_B = { default: 3 };

function parseArgs(argv) {
  const out = { campaign: 'wp0', stage: 'a', limit: 0 };
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    const next = () => argv[++i];
    if (arg === '--campaign') out.campaign = next();
    else if (arg === '--stage') out.stage = next();
    else if (arg === '--provider') out.provider = next();
    else if (arg === '--task') out.task = next();
    else if (arg === '--tasks') out.tasks = next();
    else if (arg === '--rep') out.rep = Number(next());
    else if (arg === '--reps') out.reps = Number(next());
    else if (arg === '--arm') out.arm = next();
    else if (arg === '--arms') out.arms = next();
    else if (arg === '--limit') out.limit = Number(next());
    else if (arg === '--resume') out.resume = true;
    else if (arg === '--retry-failed') out.retryFailed = true;
    else if (arg === '--cleanup') out.cleanup = true;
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
  --arm <id>          N | L0 | L0-G | L1 | RTK | CM | GR | NV | I1 | I2 | AUTO | AUTOQ | CMON (all but N/L0/L0-G/V opt-in)
  --rep <n>           one repetition
  --reps <n>          override the stage's repetition count
  --limit <n>         stop after n cells
  --resume            accepted for clarity; done cells are always skipped, pauses respected
  --retry-failed      also retry failed/timeout cells (default: skip them)
  --cleanup           remove the campaign's copies, worktrees and artifacts when done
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
  if (provider === 'ollama') return ['L0', 'L0-G'];
  if (provider === 'opencode' || provider === 'codex') return ['N', 'L0', 'L0-G', 'V'];
  return ['N', 'L0', 'L0-G'];
}

function repsFor(stage, provider) {
  const table = stage === 'b' ? REPEATS_B : REPEATS_A;
  return table[provider] ?? table.default;
}

function effortsFor(stage, provider) {
  if (provider === 'ollama') return [''];
  return stage === 'b' ? ['low', 'high'] : MODELS[provider]?.efforts ?? ['low'];
}

// Opt-in arms: never added to a campaign unless named with --arm or --arms.
// AUTO/AUTOQ: Auto at Balanced/Best quality over the linked OpenCode and Antigravity accounts;
// CMON: Code Mode on (macrotask 5, 15/12/2026).
const OPT_IN_ARMS = ['L1', ...FEATURE_ARMS, 'AUTO', 'AUTOQ', 'CMON'];
const AUTO_ARMS = { AUTO: 'default', AUTOQ: 'quality' };

function buildCells({ state, repos, tasks, stage, provider, taskId, taskIds, arm, arms, rep, reps, retryFailed }) {
  const categories = stage === 'b' ? STAGE_B : STAGE_A;
  const providers = !provider || provider === 'all' ? Object.keys(DEFAULT_BUDGET) : [provider];
  const taskFilter = taskIds ? new Set(taskIds.split(',')) : null;
  const armFilter = arms ? new Set(arms.split(',')) : null;
  const cells = [];
  for (const p of providers) {
    const config = MODELS[p];
    if (!config) continue;
    const budget = state.budget[p];
    if (!budget) continue;
    let used = 0;
    for (const task of tasks) {
      // Tasks named explicitly run regardless of the stage's default categories.
      if (!taskId && !taskFilter && !categories.has(task.category)) continue;
      if (taskId && task.id !== taskId) continue;
      if (taskFilter && !taskFilter.has(task.id)) continue;
      for (const a of [...armsFor(p), ...OPT_IN_ARMS]) {
        if (OPT_IN_ARMS.includes(a) && a !== arm && !armFilter?.has(a)) continue;
        if (task.lumenOnly && a === 'N') continue;
        if (arm && a !== arm) continue;
        if (armFilter && !armFilter.has(a)) continue;
        const repetitions = reps ?? Math.max(repsFor(stage, p), rep ?? 0);
        for (let r = 1; r <= repetitions; r++) {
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
  const prompt = Array.isArray(task.turns)
    ? task.turns.map((turn) => turn.text ?? turn.prompt ?? '').join('\n\n---\n\n')
    : task.prompt;
  await writeFile(path.join(dir, 'prompt.txt'), `${prompt}\n`, 'utf8');
  await writeFile(path.join(dir, 'result.json'), `${JSON.stringify(result, null, 2)}\n`, 'utf8');
  await writeFile(path.join(dir, 'stdout.txt'), result.stdout ?? '', 'utf8');
  await writeFile(path.join(dir, 'stderr.txt'), result.stderr ?? '', 'utf8');
  await writeFile(path.join(dir, 'checks.json'), `${JSON.stringify(checks, null, 2)}\n`, 'utf8');
  if (diff) await writeFile(path.join(dir, 'diff.patch'), diff, 'utf8');
}

async function shell(command, { cwd, timeoutMs = 900_000 } = {}) {
  const env = baseEnv({ CARGO_TARGET_DIR: process.env.CARGO_TARGET_DIR });
  if (process.platform === 'win32') {
    return runCommand('cmd.exe', ['/d', '/s', '/c', command], {
      cwd,
      env,
      timeoutMs,
      maxCapture: 16 * 1024 * 1024,
    });
  }
  return runCommand('bash', ['-lc', command], {
    cwd,
    env,
    timeoutMs,
    maxCapture: 16 * 1024 * 1024,
  });
}

async function applySetup(task, worktree) {
  const root = `${path.resolve(worktree)}${path.sep}`;
  const inside = (value) => {
    const file = path.resolve(worktree, value);
    if (!file.startsWith(root)) throw new Error(`setup path escapes the worktree: ${value}`);
    return file;
  };
  for (const step of task.setup ?? []) {
    if (step.kind === 'fixture') {
      const target = step.to ?? step.name;
      if (![step.name, target].every((name) => typeof name === 'string' && /^[a-z0-9][a-z0-9_-]*$/i.test(name))) {
        throw new Error('Fixture source and destination must be directory names');
      }
      const source = path.join(ROOT, 'tests', 'fixtures', 'bench', step.name);
      const destination = inside(target);
      await mkdir(destination);
      await cp(source, destination, { recursive: true, force: false, errorOnExist: true });
    } else if (step.kind === 'writeFile') {
      const file = inside(step.file);
      await mkdir(path.dirname(file), { recursive: true });
      await writeFile(file, typeof step.content === 'string' ? step.content : `${JSON.stringify(step.content, null, 2)}
`, 'utf8');
    } else if (step.kind === 'replace') {
      const file = inside(step.file);
      const before = await readFile(file, 'utf8');
      const occurrences = before.split(step.from).length - 1;
      if (!occurrences) throw new Error(`setup replace did not find its text in ${step.file}`);
      await writeFile(file, before.split(step.from).join(step.to), 'utf8');
    } else if (step.kind === 'command') {
      const r = await shell(step.command, {
        cwd: worktree,
        timeoutMs: (step.timeoutSeconds ?? 900) * 1000,
      });
      if (r.code !== 0) {
        throw new Error(
          `setup command failed: ${step.command}\n${(r.stderr || r.stdout || '').slice(-2000)}`,
        );
      }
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
      await writeFile(inside(step.file ?? 'bench-task.log'), body, 'utf8');
    } else {
      throw new Error(`unknown setup step ${step.kind}`);
    }
  }
}

async function gitGrep(worktree, pattern, file = null) {
  const paths = file
    ? [file]
    : [
        '.',
        ':(exclude)target',
        ':(exclude)node_modules',
        ':(exclude)dist',
        ':(exclude)LUMEN.md',
        ':(exclude).lumen',
      ];
  const r = await runCommand('git', [
    'grep',
    '-n',
    '--untracked',
    '-e',
    pattern,
    '--',
    ...paths,
  ], { cwd: worktree, timeoutMs: 120_000 });
  if (r.code === 1) return { found: false, output: '' };
  if (r.code !== 0) {
    return { found: false, output: '', error: (r.stderr || r.error || `git grep exited ${r.code}`).slice(0, 2000) };
  }
  return { found: true, output: r.stdout };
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
    } else if (
      check.kind === 'absent' ||
      check.kind === 'present' ||
      check.kind === 'absentIn' ||
      check.kind === 'presentIn'
    ) {
      const scoped = check.kind === 'absentIn' || check.kind === 'presentIn';
      const r = await gitGrep(worktree, check.pattern, scoped ? check.path : null);
      const absent = check.kind === 'absent' || check.kind === 'absentIn';
      const pass = !r.error && (absent ? !r.found : r.found);
      checks.push({
        kind: check.kind,
        pattern: check.pattern,
        path: scoped ? check.path : undefined,
        pass,
        matches: r.output.slice(0, 2000),
        error: r.error,
      });
      ok &&= pass;
    } else if (check.kind === 'answerAllOf' || check.kind === 'answerNoneOf') {
      const matches = check.patterns.map((p) => new RegExp(p, 'i').test(result.finalText ?? ''));
      const pass = check.kind === 'answerAllOf' ? matches.every(Boolean) : !matches.some(Boolean);
      checks.push({ kind: check.kind, patterns: check.patterns, matches, pass });
      ok &&= pass;
    } else if (check.kind === 'reviewAllOf' || check.kind === 'reviewNoneOf') {
      const matches = check.patterns.map((p) => new RegExp(p, 'i').test(result.reviewText ?? ''));
      const pass = check.kind === 'reviewAllOf' ? matches.every(Boolean) : !matches.some(Boolean);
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

async function runLumenArm(cell, { worktree, env, sharedMemory }) {
  const module = await import('./lumen/run.mjs');
  return module.runLumen({
    campaign: cell.campaign,
    task: cell.taskDefinition,
    worktree,
    provider: cell.provider,
    partner: AUTO_ARMS[cell.arm]
      ? cell.provider === 'opencode'
        ? 'antigravity'
        : 'opencode'
      : cell.taskDefinition.autoReview
      ? cell.provider === 'codex'
        ? 'claude'
        : 'codex'
      : null,
    model: cell.lumenModel,
    effort: cell.provider === 'antigravity' ? '' : cell.effort,
    arm: cell.arm,
    repoContext: cell.arm !== 'L0-G',
    verifyChanges: cell.arm === 'V' || cell.taskDefinition.settings?.verifyChanges === true,
    leanReplies: cell.arm === 'L1',
    settings: { ...(cell.taskDefinition.settings ?? {}), ...(cell.arm === 'CMON' ? { codeMode: 'on' } : {}),
      // Auto arms keep Auto's own choice, as if the user always pressed Use on its card.
      ...(AUTO_ARMS[cell.arm] ? { confirmAuto: false } : {}),
    },
    auto: AUTO_ARMS[cell.arm] ? { policy: AUTO_ARMS[cell.arm] } : null,
    env,
    sharedMemory,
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
    taskIds: args.tasks,
    arm: args.arm,
    arms: args.arms,
    rep: args.rep,
    reps: args.reps,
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
    const repoDir = await ensureRepo(repo, reposRoot);
    const baseSha = cell.taskDefinition.baseSha || repo.sha;
    const worktree = path.join(
      worktreesRoot,
      sanitize(args.campaign),
      `${sanitize(cell.task)}-${sanitize(cell.arm)}-r${cell.rep}`,
    );
    cell.campaign = args.campaign;
    cell.artifacts = artifactDir(args.campaign, cell);
    await mkdir(cell.artifacts, { recursive: true });
    let site = null;
    try {
      // N7 tasks browse a local fixture site, started for the cell only.
      if (JSON.stringify(cell.taskDefinition).includes('{{N7_URL}}')) {
        site = await (await import('../../fixtures/bench/n7/server.mjs')).serveWorkflow();
        cell.taskDefinition = JSON.parse(JSON.stringify(cell.taskDefinition).replaceAll('{{N7_URL}}', site.url));
      }
      await prepareWorktree({ repoDir, sha: baseSha, target: worktree });
      await applySetup(cell.taskDefinition, worktree);
      cell.feature = await applyFeature({ arm: cell.arm, task: cell.taskDefinition, provider: cell.provider, worktree, artifacts: cell.artifacts });
    } catch (error) {
      console.error(`${cell.id} setup failed: ${error.message ?? error}`);
      site?.close();
      await removeWorktree(repoDir, worktree).catch(() => {});
      continue;
    }
    reserve(state, cell.provider);
    await saveState(state);
    const started = Date.now();
    let result;
    let checks;
    let row;
    let reason;
    let finalized = false;
    try {
      try {
        result =
          cell.arm === 'N'
            ? await runNative(cell, { worktree })
            : await runLumenArm(cell, { worktree, env: cell.feature.env, sharedMemory: cell.feature.sharedMemory });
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
      checks = await verify(cell.taskDefinition, result, worktree);
      if (result.daemonBuild) state.base.daemonBuild = result.daemonBuild;
      const diff = (await runCommand('git', ['diff', '--binary'], { cwd: worktree, timeoutMs: 60_000 })).stdout;
      row = {
        provider: cell.provider,
        model: cell.model,
        effort: cell.effort,
        arm: cell.arm,
        task: cell.task,
        rep: cell.rep,
        success: checks.ok,
        tokens: tokenRow(result),
        context_used: result.contextUsed ?? null,
        answer_chars: result.answerChars ?? null,
        tool_calls: result.toolCalls ?? 0,
        tool_result_bytes: null,
        round_trips: result.assistantMessages ?? 0,
        reviewer: result.reviewerProvider ?? null,
        reviewer_model: result.reviewerModel ?? null,
        reviewer_input: result.reviewerInput ?? 0,
        review_rounds: result.reviews?.length ?? 0,
        review_chars: result.reviewText?.length ?? 0,
        wall_ms: result.wallMs ?? Date.now() - started,
        quota_before: result.quota?.before ?? null,
        quota_after: result.quota?.after ?? null,
        daemon_build: result.daemonBuild ?? null,
        routing: result.routing ?? null,
        graph_calls: (result.toolNames ?? []).filter((n) => /lumen_graph|mcp__lumen_graph/.test(n)).length,
        feature: await featureReport({ arm: cell.arm, artifacts: cell.artifacts }).catch((error) => ({ error: String(error) })),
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
      finalized = true;
      reason = pauseReason({
        text: [...(result.errors ?? []), ...(result.quotaSnapshot ?? [])].join('\n'),
        stderr: result.stderr,
        exitCode: result.exitCode,
      });
      if (reason) {
        pauseProvider(state, cell.provider, `${reason.kind}: ${reason.text}`, `run.mjs --unpause ${cell.provider}`);
        await writePause(state, cell.provider, `${reason.kind}: ${reason.text}`, 'verifica login e quota');
      }
      await saveState(state);
      await writeResume(state);
      executed += 1;
      console.log(
        `${cell.id} -> ${checks.ok ? 'ok' : 'fail'} (${row.tokens ? `${row.tokens.input_uncached}+${row.tokens.cache_read} in, ${row.tokens.output} out` : 'usage unavailable'}, ${row.wall_ms} ms)`,
      );
      if (reason) console.log(`paused ${cell.provider}: ${reason.kind}`);
    } catch (error) {
      const message = String(error.message ?? error);
      markCell(state, cell.id, {
        status: 'abandoned',
        provider: cell.provider,
        attempts: (state.cells[cell.id]?.attempts ?? 0) + 1,
        success: false,
        artifact: cell.artifacts,
        errors: [message],
      });
      await saveState(state).catch(() => {});
      await writeResume(state, `Cella ${cell.id} abbandonata: ${message}`).catch(() => {});
      console.error(`${cell.id} abandoned: ${message}`);
    } finally {
      site?.close();
      await cell.feature?.cleanup?.().catch((error) => console.warn(`feature cleanup failed: ${error.message ?? error}`));
      await removeWorktree(repoDir, worktree).catch((error) => {
        console.warn(`worktree cleanup deferred for ${worktree}: ${error.message ?? error}`);
      });
      if (!finalized) executed += 1;
    }
  }
  await writeResume(state);
  console.log(`Executed ${executed} cells. State: notes/bench-results/${args.campaign}/state.json`);
  if (args.cleanup) {
    await rm(campaignResults(args.campaign), { recursive: true, force: true });
    console.log(`Removed ${campaignResults(args.campaign)}`);
  }
}

await main();
