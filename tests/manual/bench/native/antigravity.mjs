// Native Antigravity arm. It uses a copy of Lumen's isolated Google home with
// Lumen's own MCP entries stripped, so the CLI sees the same login but none of
// Lumen's tools.
import { mkdir, readdir, readFile, writeFile } from 'node:fs/promises';
import path from 'node:path';
import { copyTree, pathExists, runCommand } from '../lib/exec.mjs';
import { campaignResults } from '../lib/state.mjs';

function command() {
  return process.platform === 'win32' ? 'agy.exe' : 'agy';
}

function cleanEnv(extra = {}) {
  const env = { ...process.env, ...extra };
  for (const key of ['GOOGLE_API_KEY', 'GEMINI_API_KEY', 'GOOGLE_APPLICATION_CREDENTIALS']) delete env[key];
  return env;
}

async function accountsRoot() {
  const appData = process.env.APPDATA;
  if (!appData) throw new Error('APPDATA is unavailable; cannot locate Lumen accounts');
  return path.join(appData, 'io.github.andrea17982.lumen', 'accounts');
}

export async function findGoogleHome() {
  const explicit = process.env.LUMEN_BENCH_ANTIGRAVITY_HOME;
  if (explicit) return explicit;
  const root = await accountsRoot();
  const entries = await readdir(root, { withFileTypes: true }).catch(() => []);
  for (const entry of entries) {
    if (!entry.isDirectory()) continue;
    const dir = path.join(root, entry.name);
    if (await pathExists(path.join(dir, '.gemini'))) return dir;
  }
  throw new Error('No isolated Antigravity home found. Sign in to Antigravity in Lumen first.');
}

export async function prepareAntigravityHome(campaign) {
  const source = await findGoogleHome();
  const target = path.join(campaignResults(campaign), 'homes', 'antigravity-native');
  const user = path.join(campaignResults(campaign), 'homes', 'antigravity-user');
  await mkdir(user, { recursive: true });
  await copyTree(source, target, {
    filter: (from) => {
      const name = path.basename(from);
      return from === source || name === '.gemini' || from.includes(`${path.sep}.gemini${path.sep}`);
    },
  });
  const configPath = path.join(target, '.gemini', 'config', 'mcp_config.json');
  if (await pathExists(configPath)) {
    const raw = await readFile(configPath, 'utf8').catch(() => '');
    let config = {};
    if (raw.trim()) {
      try {
        config = JSON.parse(raw);
      } catch {
        config = {};
      }
    }
    if (config.mcpServers && typeof config.mcpServers === 'object') {
      for (const name of Object.keys(config.mcpServers)) {
        if (name === 'lumen_graph' || name.startsWith('lumen_shared_')) delete config.mcpServers[name];
      }
    }
    await writeFile(configPath, `${JSON.stringify(config, null, 2)}\n`, 'utf8');
  }
  await writeFile(
    path.join(target, '.gemini', 'lumen-bench-home.json'),
    `${JSON.stringify({ provider: 'antigravity', sourceAccount: path.basename(source) }, null, 2)}\n`,
    'utf8',
  );
  return { home: target, user };
}

export function parseAntigravity(text) {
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
    const event = v.event ?? v.type ?? '';
    if (event === 'step_update') {
      const step = v.step_update ?? {};
      if (step.step_type === 'agent_response') {
        if (typeof step.text_delta === 'string') out.finalText += step.text_delta;
        if (step.state === 'DONE' || step.state === 'ACTIVE') out.assistantMessages = 1;
      }
      if (step.step_type === 'tool' || step.tool_info) {
        out.toolCalls += 1;
        if (step.tool_info?.name) out.toolNames.push(step.tool_info.name);
      }
      const usage = step.usage;
      if (usage) {
        out.usage.input = Math.max(out.usage.input, Number(usage.input_tokens ?? 0));
        out.usage.cacheRead = Math.max(
          out.usage.cacheRead,
          Number(usage.cache_read_tokens ?? usage.cached_tokens ?? 0),
        );
        out.usage.output = Math.max(out.usage.output, Number(usage.output_tokens ?? 0));
      }
    } else if (event === 'result') {
      const result = v.result ?? {};
      if (result.status === 'SUCCESS') {
        if (typeof result.response === 'string') out.finalText = result.response;
      } else {
        out.errors.push(String(result.error ?? result.status ?? 'Antigravity turn failed'));
      }
      const usage = result.usage ?? {};
      out.usage.input = Math.max(out.usage.input, Number(usage.input_tokens ?? 0));
      out.usage.cacheRead = Math.max(
        out.usage.cacheRead,
        Number(usage.cache_read_tokens ?? usage.cached_tokens ?? 0),
      );
      out.usage.output = Math.max(out.usage.output, Number(usage.output_tokens ?? 0));
    } else if (event === 'tool_call' || event === 'tool_use') {
      out.toolCalls += 1;
    }
  }
  out.usage.uncached = Math.max(0, out.usage.input - out.usage.cacheRead);
  return out;
}

export async function runNative({ campaign, task, worktree, model, effort, logDir }) {
  const { home, user } = await prepareAntigravityHome(campaign);
  const args = ['--output-format', 'stream-json'];
  if (task.permission === 'read-only') args.push('--mode', 'plan');
  else if (task.permission === 'file-edits') args.push('--mode', 'accept-edits');
  else args.push('--dangerously-skip-permissions');
  if (model) args.push('--model', model);
  if (effort) args.push('--effort', effort);
  args.push(`--print=${task.prompt}`);
  const r = await runCommand(command(), args, {
    cwd: worktree,
    env: cleanEnv({ HOME: home, USERPROFILE: home, LUMEN_BENCH: '1' }),
    timeoutMs: (task.timeoutSeconds ?? 900) * 1000,
    maxCapture: 32 * 1024 * 1024,
  });
  const parsed = parseAntigravity(r.stdout);
  return {
    ...parsed,
    exitCode: r.code,
    timedOut: r.timedOut,
    wallMs: r.durationMs,
    stderr: r.stderr,
    stdout: r.stdout,
    home,
  };
}
