// Native Codex arm. Codex is paused on quota at the time of writing; the runner
// exists so the cells can resume from state without new code.
import { mkdir, readdir, writeFile } from 'node:fs/promises';
import path from 'node:path';
import { copyTree, pathExists, runCommand } from '../lib/exec.mjs';
import { campaignResults } from '../lib/state.mjs';

function command() {
  return process.platform === 'win32' ? 'codex.cmd' : 'codex';
}

function cleanEnv(extra = {}) {
  const env = { ...process.env, ...extra };
  for (const key of ['OPENAI_API_KEY', 'CODEX_API_KEY', 'CODEX_ACCESS_TOKEN']) delete env[key];
  return env;
}

async function accountsRoot() {
  const appData = process.env.APPDATA;
  if (!appData) throw new Error('APPDATA is unavailable; cannot locate Lumen accounts');
  return path.join(appData, 'io.github.andrea17982.lumen', 'accounts');
}

export async function findCodexHome() {
  const explicit = process.env.LUMEN_BENCH_CODEX_HOME;
  if (explicit) return explicit;
  const root = await accountsRoot();
  const entries = await readdir(root, { withFileTypes: true }).catch(() => []);
  for (const entry of entries) {
    if (!entry.isDirectory()) continue;
    const dir = path.join(root, entry.name);
    if (await pathExists(path.join(dir, 'auth.json'))) return dir;
  }
  throw new Error('No isolated Codex home found. Sign in to Codex in Lumen first.');
}

export async function prepareCodexHome(campaign) {
  const source = await findCodexHome();
  const target = path.join(campaignResults(campaign), 'homes', 'codex-native');
  const user = path.join(campaignResults(campaign), 'homes', 'codex-user');
  await mkdir(user, { recursive: true });
  await copyTree(source, target, {
    filter: (from) => from === source || path.basename(from) === 'auth.json',
  });
  await writeFile(
    path.join(target, 'lumen-bench-home.json'),
    `${JSON.stringify({ provider: 'codex', sourceAccount: path.basename(source) }, null, 2)}\n`,
    'utf8',
  );
  return { home: target, user };
}

export function parseCodex(text) {
  const out = {
    finalText: '',
    usage: { input: 0, cacheRead: 0, cacheWrite: 0, output: 0, costUsd: null },
    toolCalls: 0,
    assistantMessages: 0,
    toolNames: [],
    errors: [],
  };
  for (const line of String(text).split('\n')) {
    if (!line.trim()) continue;
    let v;
    try {
      v = JSON.parse(line);
    } catch {
      continue;
    }
    const params = v.params ?? v;
    const item = params.item ?? params;
    if (item?.type === 'agentMessage' && typeof item.text === 'string') {
      out.finalText = item.text;
      out.assistantMessages += 1;
    }
    if (item?.type === 'commandExecution' || item?.type === 'mcpToolCall') {
      out.toolCalls += 1;
      if (item.tool) out.toolNames.push(item.tool);
    }
    const usage = params.usage ?? params.tokenUsage?.last ?? {};
    out.usage.input = Math.max(out.usage.input, Number(usage.inputTokens ?? usage.input_tokens ?? 0));
    out.usage.cacheRead = Math.max(out.usage.cacheRead, Number(usage.cachedInputTokens ?? usage.cache_read_input_tokens ?? 0));
    out.usage.output = Math.max(out.usage.output, Number(usage.outputTokens ?? usage.output_tokens ?? 0));
    if (params.error) out.errors.push(String(params.error.message ?? params.error));
  }
  return out;
}

export async function runNative({ campaign, task, worktree, model, effort, logDir }) {
  const { home, user } = await prepareCodexHome(campaign);
  const args = ['exec', '--json', '--ignore-user-config', '-'];
  if (model) args.push('-m', model);
  if (effort) args.push('-c', `model_reasoning_effort=${JSON.stringify(effort)}`);
  if (task.permission === 'read-only') args.push('-s', 'read-only');
  else if (task.permission === 'file-edits') args.push('-s', 'workspace-write');
  else args.push('--dangerously-bypass-approvals-and-sandbox');
  const r = await runCommand(command(), args, {
    cwd: worktree,
    env: cleanEnv({ CODEX_HOME: home, HOME: user, USERPROFILE: user, LUMEN_BENCH: '1' }),
    input: task.prompt,
    timeoutMs: (task.timeoutSeconds ?? 900) * 1000,
    shell: process.platform === 'win32',
    maxCapture: 32 * 1024 * 1024,
  });
  const parsed = parseCodex(r.stdout);
  return {
    ...parsed,
    exitCode: r.code,
    timedOut: r.timedOut,
    wallMs: r.durationMs,
    stderr: r.stderr,
    stdout: r.stdout,
  };
}
