// Lumen arm: a daemon started on a copy of the owner's data dir. The live data
// dir is never opened. Each provider/arm pair keeps its own copy so sessions,
// quota and repoContext flags cannot leak between cells.
import { lstat, mkdir, readdir, readFile, realpath, rm, symlink, writeFile } from 'node:fs/promises';
import path from 'node:path';
import { DatabaseSync, backup } from 'node:sqlite';
import { daemonClient, sleep } from '../../../daemon-harness.mjs';

// A deadline raced against a call: unreferenced, so a won race leaves no timer keeping the
// runner alive until it fires (a 20-minute task timeout used to idle every cell that long).
const deadline = (ms) => new Promise((resolve) => setTimeout(resolve, ms).unref());
import { copyTree, pathExists, runCommand } from '../lib/exec.mjs';
import { campaignResults } from '../lib/state.mjs';
import { benchHome, rotatesCredentials, tidyBenchHome } from '../lib/homes.mjs';

function sourceRoot() {
  const appData = process.env.APPDATA;
  if (!appData) throw new Error('APPDATA is unavailable; cannot locate the live Lumen data dir');
  return path.join(appData, 'io.github.andrea17982.lumen');
}

async function copyFile(source, target) {
  if (!(await pathExists(source))) return;
  await mkdir(path.dirname(target), { recursive: true });
  await copyTree(source, target);
}

async function linkAccount(sourceAccount, targetAccount, provider) {
  await mkdir(path.dirname(targetAccount), { recursive: true });
  if (rotatesCredentials(provider)) {
    // Never a copy: the junction makes the cell use the bench sign-in in place, so a renewal
    // rotates only the bench token. Claude Code writes no session transcript through a
    // junction, so --resume follow-ups start a new session in these cells.
    await rm(targetAccount, { force: true, recursive: true });
    await symlink(await benchHome(provider), targetAccount, 'junction');
    return;
  }
  // Antigravity keeps its token in the OS keychain: its folder holds no credential.
  const gemini = path.join(sourceAccount, '.gemini');
  if (await pathExists(gemini)) {
    await copyTree(gemini, path.join(targetAccount, '.gemini'), {
      filter: (from) => !/conversation_summaries\.db(?:-wal|-shm)?$|cli\.log$/.test(from),
    });
  }
}

// A data dir made before bench homes may hold copied OAuth credentials: it is rebuilt
// unless its account folder is the junction to the current bench home.
async function linkedInPlace(target, current, provider) {
  if (!current.accountId) return false;
  if (!rotatesCredentials(provider)) return true;
  const folder = path.join(target, 'accounts', current.accountId);
  try {
    if (!(await lstat(folder)).isSymbolicLink()) return false;
    const [linked, home] = await Promise.all([realpath(folder), realpath(await benchHome(provider))]);
    return linked.toLowerCase() === home.toLowerCase();
  } catch {
    return false;
  }
}

export async function prepareDataDir({ campaign, provider, partner, arm, repoContext, onlyLinked = false }) {
  const source = sourceRoot();
  const target = path.join(campaignResults(campaign), 'data', `${provider}-${arm}`);
  const marker = path.join(target, 'lumen-bench-data.json');
  if (await pathExists(marker)) {
    const current = JSON.parse(await readFile(marker, 'utf8'));
    if (current.repoContext === repoContext && current.provider === provider && current.partner === partner && Boolean(current.onlyLinked) === onlyLinked && (await linkedInPlace(target, current, provider))) {
      return target;
    }
  }
  await rm(target, { force: true, recursive: true });
  await mkdir(target, { recursive: true });
  await copyFile(path.join(source, 'usage.json'), path.join(target, 'usage.json'));
  {
    const live = new DatabaseSync(path.join(source, 'lumen.db'), { readOnly: true });
    try {
      await backup(live, path.join(target, 'lumen.db'));
    } finally {
      live.close();
    }
  }
  const settings = JSON.parse((await readFile(path.join(source, 'settings.json'), 'utf8').catch(() => '{}')));
  settings.repoContext = repoContext;
  await writeFile(path.join(target, 'settings.json'), `${JSON.stringify(settings, null, 2)}\n`, 'utf8');
  const accounts = await readdir(path.join(source, 'accounts'), { withFileTypes: true }).catch(() => []);
  const providerId = provider === 'codex' ? 'gpt' : provider;
  const partnerId = partner ? (partner === 'codex' ? 'gpt' : partner) : null;
  let rows = [];
  try {
    const db = new DatabaseSync(path.join(target, 'lumen.db'), { readOnly: true });
    try {
      rows = partnerId
        ? db
            .prepare('SELECT id, provider FROM accounts WHERE provider=? OR provider=?')
            .all(providerId, partnerId)
        : db.prepare('SELECT id, provider FROM accounts WHERE provider=?').all(providerId);
      if (!rows.some((r) => r.provider === providerId)) {
        throw new Error(`No ${providerId} account in the copied Lumen data dir`);
      }
      if (partnerId && !rows.some((r) => r.provider === partnerId)) {
        throw new Error(`No ${partnerId} reviewer account in the copied Lumen data dir`);
      }
    } finally {
      db.close();
    }
  } catch (error) {
    throw new Error(`Cannot read the copied account table: ${error.message ?? error}`);
  }
  // One account per provider in the cell: the first that has a folder, linked to its bench home.
  const pick = (id) => {
    const ids = rows.filter((r) => r.provider === id).map((r) => r.id);
    return accounts.find((entry) => entry.isDirectory() && ids.includes(entry.name))?.name ?? ids[0];
  };
  const accountId = pick(providerId);
  const partnerAccountId = partnerId ? pick(partnerId) : null;
  for (const [id, name] of [[accountId, provider], [partnerAccountId, partner]]) {
    if (id) await linkAccount(path.join(source, 'accounts', id), path.join(target, 'accounts', id), name);
  }
  if (onlyLinked) {
    // Auto arms: Auto may route to any account it sees, so the copy keeps only the linked ones.
    // Every other account (and the owner's real Claude/ChatGPT sign-ins) is out of reach.
    const db = new DatabaseSync(path.join(target, 'lumen.db'));
    try {
      const keep = [accountId, partnerAccountId].filter(Boolean);
      db.prepare(`DELETE FROM accounts WHERE id NOT IN (${keep.map(() => '?').join(',')})`).run(...keep);
    } finally {
      db.close();
    }
  }
  await writeFile(
    marker,
    `${JSON.stringify({ campaign, provider, partner, arm, repoContext, onlyLinked, accountId, partnerAccountId, copiedAt: new Date().toISOString() }, null, 2)}\n`,
    'utf8',
  );
  return target;
}

export function parseLumen(messages, writerProvider = null) {
  const message = messages.at(-1) ?? {};
  const activities = message.activity ?? [];
  const out = {
    finalText: message.text ?? '',
    usage: { input: 0, cacheRead: 0, cacheWrite: 0, output: 0, costUsd: null },
    toolCalls: 0,
    assistantMessages: 0,
    toolNames: [],
    errors: [],
    quota: [],
    validation: [],
    reviews: [],
    reviewText: '',
    reviewerProvider: null,
    reviewerInput: 0,
    reviewerModel: null,
  };
  let lastModel = null;
  out.routing = { plan: null, models: [], route: null, providers: [] };
  for (const activity of activities) {
    if (activity.kind === 'model') {
      lastModel = activity.text;
      out.routing.models.push(activity.text);
    }
    if (activity.kind === 'plan' && !out.routing.plan) out.routing.plan = activity.text;
    if (activity.kind === 'route' && !out.routing.route) out.routing.route = activity.text;
    if (activity.kind === 'usage') {
      try {
        const p = JSON.parse(activity.text).provider;
        if (p && !out.routing.providers.includes(p)) out.routing.providers.push(p);
      } catch {}
    }
    if (activity.kind === 'native-usage') {
      try {
        const usage = JSON.parse(activity.text);
        out.usage.input = Math.max(out.usage.input, Number(usage.inputTokens ?? 0));
        out.usage.cacheRead = Math.max(out.usage.cacheRead, Number(usage.cachedTokens ?? 0));
        out.usage.output = Math.max(out.usage.output, Number(usage.outputTokens ?? 0));
      } catch {}
    }
    if (activity.kind === 'usage') {
      try {
        const parsed = JSON.parse(activity.text);
        if (typeof parsed.latest === 'number') out.usage.input = Math.max(out.usage.input, parsed.latest);
        if (parsed.provider && writerProvider && parsed.provider !== writerProvider) {
          out.reviewerProvider = parsed.provider;
          out.reviewerInput = Math.max(out.reviewerInput, Number(parsed.latest ?? 0));
        }
      } catch {
        const n = Number(activity.text);
        if (Number.isFinite(n)) out.usage.input = Math.max(out.usage.input, n);
      }
    }
    if (activity.kind === 'tool') {
      out.toolCalls += 1;
      out.toolNames.push(activity.text);
    }
    if (activity.kind === 'tool-start') out.assistantMessages += 1;
    if (activity.kind === 'error') out.errors.push(activity.text);
    if (activity.kind === 'quota') out.quota.push(activity.text);
    if (activity.kind === 'validation') out.validation.push(activity.text);
    if (activity.kind === 'review') {
      out.reviews.push(activity.text);
      if (!out.reviewerModel) out.reviewerModel = lastModel;
    }
  }
  out.reviewText = out.reviews.join('\n\n');
  if (out.toolCalls === 0) out.assistantMessages = Math.max(1, out.assistantMessages);
  else if (out.assistantMessages === 0) out.assistantMessages = 1;
  out.usage.uncached = Math.max(
    0,
    out.usage.input - out.usage.cacheRead - out.usage.cacheWrite,
  );
  return out;
}

// What Auto chose, from every message of the session: the route verdict and run options sit on
// the request, the plan, models and per-provider usage on the replies.
export function routingOf(messages) {
  const out = { route: [], runOptions: [], plans: [], models: [], providers: [] };
  for (const message of messages) {
    for (const a of message.activity ?? []) {
      if (a.kind === 'route') out.route.push(a.text);
      if (a.kind === 'run-options') out.runOptions.push(a.text);
      if (a.kind === 'plan') out.plans.push(a.text);
      if (a.kind === 'model') out.models.push(a.text);
      if (a.kind === 'usage') {
        try {
          const p = JSON.parse(a.text).provider;
          if (p && !out.providers.includes(p)) out.providers.push(p);
        } catch {}
      }
    }
  }
  return out;
}

export async function runLumen({
  campaign,
  task,
  worktree,
  provider,
  partner,
  model,
  effort,
  arm,
  repoContext,
  verifyChanges = false,
  leanReplies = false,
  settings: overrides = {},
  env = {},
  sharedMemory = null,
  auto = null,
  logDir,
}) {
  await tidyBenchHome(provider);
  // A reviewer also writes to its home (Codex records project trust): tidy it the same way.
  if (partner) await tidyBenchHome(partner);
  const data = await prepareDataDir({ campaign, provider, partner, arm, repoContext, onlyLinked: Boolean(auto) });
  // A memory task's global preferences: written for this cell only, removed after it, so the
  // reused data dir never carries them into another task.
  const globalMemory = path.join(data, 'shared', 'MEMORY.md');
  await rm(globalMemory, { force: true });
  if (sharedMemory) {
    await mkdir(path.dirname(globalMemory), { recursive: true });
    await writeFile(globalMemory, sharedMemory, 'utf8');
  }
  {
    const settingsPath = path.join(data, 'settings.json');
    const settings = JSON.parse(await readFile(settingsPath, 'utf8'));
    settings.verifyChanges = verifyChanges;
    settings.leanReplies = leanReplies;
    // A task's own settings, then a whole-campaign override (`LUMEN_BENCH_SETTINGS`, JSON): the
    // bare-vs-full comparison turns every optimisation off or on this way.
    Object.assign(settings, overrides, JSON.parse(process.env.LUMEN_BENCH_SETTINGS || '{}'));
    await writeFile(settingsPath, `${JSON.stringify(settings, null, 2)}\n`, 'utf8');
  }
  // `env`: what a Round 4 arm's tool needs in the agents' environment (PATH, its own state).
  // `LUMEN_BENCH_DAEMON`: a candidate daemon build measured against this checkout's.
  const executable = process.env.LUMEN_BENCH_DAEMON ? path.resolve(process.env.LUMEN_BENCH_DAEMON) : undefined;
  const client = await daemonClient(data, executable, { useFixtures: false, cleanEnv: true, env });
  const daemon = client.start();
  let stderr = '';
  daemon.stderr.on('data', (chunk) => {
    stderr += chunk;
  });
  const call = async (command, args = {}, timeoutMs = 15_000) =>
    Promise.race([
      client.call(command, args),
      deadline(timeoutMs).then(() => {
        throw new Error(`IPC ${command} timed out`);
      }),
    ]);
  const result = {
    finalText: '',
    usage: { input: 0, cacheRead: 0, cacheWrite: 0, output: 0, costUsd: null },
    toolCalls: 0,
    assistantMessages: 0,
    toolNames: [],
    errors: [],
    quota: [],
    quotaSnapshot: [],
    daemonBuild: null,
    validation: [],
    reviews: [],
    reviewText: '',
    reviewerProvider: null,
    reviewerInput: 0,
    reviewerModel: null,
    exitCode: 0,
    timedOut: false,
    wallMs: 0,
    stderr: '',
    stdout: '',
  };
  const started = Date.now();
  try {
    await client.ready();
    result.daemonBuild = client.build;
    const accounts = await call('list_accounts');
    const wanted = provider === 'codex' ? 'gpt' : provider;
    // The cell uses the one account linked to the bench sign-in.
    const linked = JSON.parse(await readFile(path.join(data, 'lumen-bench-data.json'), 'utf8')).accountId;
    // Never another account of the provider: only the linked one uses the bench sign-in.
    const account = accounts.find((a) => a.id === linked && a.provider === wanted);
    if (!account) throw new Error(`No ${wanted} account in the copied Lumen data dir`);
    const readQuota = async () => {
      const rows = await call('get_usage', {}, 15_000).catch(() => []);
      const row = rows.find((usage) => usage.accountId === account.id || usage.account_id === account.id);
      const window = row?.windows?.[0];
      return {
        usedPercent: window?.usedPercent ?? window?.used_percent ?? null,
        resetsAt: window?.resetsAt ?? window?.resets_at ?? null,
        source: row?.source ?? null,
      };
    };
    const quotaBefore = await readQuota();
    const session = await call('create_session', { workspace: worktree });
    const turns =
      Array.isArray(task.turns) && task.turns.length
        ? task.turns
        : [{ text: task.prompt, permission: task.permission, model, effort }];
    const timeout = (task.timeoutSeconds ?? 900) * 1000;
    let lastMessages = [];
    for (const turn of turns) {
      const sent = client
        .call('send_message', {
          id: session.id,
          text: turn.text ?? turn.prompt ?? '',
          options: {
            // Auto arms: Auto picks the account, model and effort among the linked accounts.
            ...(auto
              ? { mode: 'auto', model: null, effort: '', autoPolicy: auto.policy ?? 'default' }
              : {
                  mode: account.provider,
                  accountId: account.id,
                  model: turn.model ?? model ?? null,
                  effort: turn.effort ?? effort ?? '',
                }),
            accessMode: turn.permission ?? task.permission,
            autoReview: turn.autoReview ?? task.autoReview ?? false,
          },
        })
        .catch((error) => ({ error: String(error) }));
      const raced = await Promise.race([
        sent.then((value) => ({ value })),
        deadline(timeout).then(() => ({ timeout: true })),
      ]);
      if (raced.timeout) {
        result.timedOut = true;
        await call('cancel_run', { id: session.id }, 10_000).catch(() => {});
        break;
      }
      if (raced.value?.error) {
        result.errors.push(raced.value.error);
        break;
      }
      const idleLimit = Math.ceil(timeout / 200);
      for (let i = 0; i < idleLimit; i++) {
        const status = await call('__status', {}, 5_000).catch(() => ({ idle: true }));
        if (status.idle) break;
        await sleep(200);
      }
      const messages = await call('get_messages', { id: session.id });
      lastMessages = messages;
      const parsed = parseLumen(messages, provider === 'codex' ? 'gpt' : provider);
      result.finalText = parsed.finalText || result.finalText;
      result.toolCalls += parsed.toolCalls;
      result.assistantMessages += parsed.assistantMessages;
      result.toolNames.push(...parsed.toolNames);
      result.errors.push(...parsed.errors);
      result.quota.push(...parsed.quota);
      result.validation.push(...parsed.validation);
      result.reviews.push(...parsed.reviews);
      result.reviewText = parsed.reviewText || result.reviewText;
      result.reviewerProvider = parsed.reviewerProvider ?? result.reviewerProvider;
      result.reviewerModel = parsed.reviewerModel ?? result.reviewerModel;
      result.reviewerInput = Math.max(result.reviewerInput, parsed.reviewerInput);
      result.usage.input = Math.max(result.usage.input, parsed.usage.input);
      result.usage.cacheRead = Math.max(result.usage.cacheRead, parsed.usage.cacheRead);
      result.usage.cacheWrite = Math.max(result.usage.cacheWrite, parsed.usage.cacheWrite);
      result.usage.output = Math.max(result.usage.output, parsed.usage.output);
      result.usage.costUsd = Math.max(result.usage.costUsd ?? 0, parsed.usage.costUsd ?? 0);
      if (provider === 'opencode' && parsed.usage.input > 0) {
        // ACP `used` is context occupancy, not the last request's input tokens.
        result.contextUsed = Math.max(result.contextUsed ?? 0, parsed.usage.input);
      }
    }
    if (provider === 'opencode' && (result.contextUsed ?? 0) > 0) {
      result.usage = { input: 0, cacheRead: 0, cacheWrite: 0, output: 0, costUsd: null };
    }
    // Every assistant reply of the session, so multi-turn tasks count each answer once.
    // A turn that timed out or failed was never read: its size is unknown, not zero.
    result.answerChars =
      result.timedOut || result.errors.length
        ? null
        : lastMessages
            .filter((m) => m.role === 'assistant')
            .reduce((sum, m) => sum + (m.text ?? '').length, 0);
    result.quotaSnapshot = result.quota;
    result.quota = { before: quotaBefore, after: await readQuota() };
    result.stdout = JSON.stringify(lastMessages);
    result.routing = routingOf(lastMessages);
  } catch (error) {
    result.errors.push(String(error.message ?? error));
    result.exitCode = 1;
  } finally {
    result.wallMs = Date.now() - started;
    result.stderr = stderr;
    await call('__shutdown', {}, 5_000).catch(() => {});
    await rm(globalMemory, { force: true }).catch(() => {});
    await Promise.race([new Promise((resolve) => daemon.once('exit', resolve)), deadline(5000)]);
    if (daemon.exitCode === null) {
      await runCommand('taskkill.exe', ['/pid', String(daemon.pid), '/T', '/F'], {
        timeoutMs: 10_000,
      }).catch(() => {});
    }
  }
  return result;
}
