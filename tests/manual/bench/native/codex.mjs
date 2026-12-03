// Native Codex arm. Codex is paused on quota at the time of writing; the runner
// exists so the cells can resume from state without new code.
import { mkdir, readdir, writeFile } from 'node:fs/promises';
import path from 'node:path';
import { baseEnv, copyTree, pathExists, runCommand } from '../lib/exec.mjs';
import { campaignResults } from '../lib/state.mjs';

function command() {
  return process.platform === 'win32' ? 'codex.cmd' : 'codex';
}

function cleanEnv(extra = {}) {
  return baseEnv(extra);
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
    const item = params.item ?? v.item;
    if (item?.type === 'agent_message' && typeof item.text === 'string') {
      out.finalText = item.text;
      out.assistantMessages += 1;
    }
    if (
      item?.type === 'command_execution' ||
      item?.type === 'mcp_tool_call' ||
      item?.type === 'file_change'
    ) {
      out.toolCalls += 1;
      if (item.tool) out.toolNames.push(item.tool);
    }
    const usage = params.usage ?? v.usage ?? params.tokenUsage?.last ?? {};
    out.usage.input = Math.max(out.usage.input, Number(usage.input_tokens ?? usage.inputTokens ?? 0));
    out.usage.cacheRead = Math.max(
      out.usage.cacheRead,
      Number(usage.cached_input_tokens ?? usage.cachedInputTokens ?? 0),
    );
    out.usage.cacheWrite = Math.max(
      out.usage.cacheWrite,
      Number(usage.cache_write_input_tokens ?? 0),
    );
    out.usage.output = Math.max(
      out.usage.output,
      Number(usage.output_tokens ?? usage.outputTokens ?? 0),
    );
    if (v.type === 'turn.failed' || params.error) {
      out.errors.push(String(params.error?.message ?? params.error ?? 'Codex turn failed'));
    }
  }
  out.usage.uncached = Math.max(
    0,
    out.usage.input - out.usage.cacheRead - out.usage.cacheWrite,
  );
  return out;
}

export async function runNative({ campaign, task, worktree, model, effort, logDir }) {
  const { home, user } = await prepareCodexHome(campaign);
  const args = ['exec', '--json', '--ignore-user-config'];
  if (process.platform === 'win32') args.push('-c', 'windows.sandbox="unelevated"');
  args.push('-');
  if (model) args.push('-m', model);
  if (effort) args.push('-c', `model_reasoning_effort=${JSON.stringify(effort)}`);
  if (task.permission === 'read-only') args.push('-s', 'read-only');
  else if (task.permission === 'file-edits') args.push('-s', 'workspace-write');
  else args.push('--dangerously-bypass-approvals-and-sandbox');
  const r = await runCommand(command(), args, {
    cwd: worktree,
    env: cleanEnv({ CODEX_HOME: home, LUMEN_BENCH: '1' }),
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
