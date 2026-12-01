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
    const config = JSON.parse(await readFile(configPath, 'utf8'));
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
    const type = v.type ?? '';
    if (type === 'result') {
      if (typeof v.result === 'string') out.finalText = v.result;
      if (v.is_error) out.errors.push(String(v.result ?? 'Antigravity reported an error'));
      const usage = v.usage ?? {};
      out.usage.input = Number(usage.input_tokens ?? usage.inputTokens ?? 0);
      out.usage.cacheRead = Number(usage.cache_read_input_tokens ?? usage.cachedTokens ?? 0);
      out.usage.cacheWrite = Number(usage.cache_creation_input_tokens ?? 0);
      out.usage.output = Number(usage.output_tokens ?? usage.outputTokens ?? 0);
    }
    if (type === 'assistant') {
      out.assistantMessages += 1;
      for (const part of v.message?.content ?? []) {
        if (part.type === 'text' && part.text) out.finalText += part.text;
        if (part.type === 'tool_use' || part.type === 'tool_call') {
          out.toolCalls += 1;
          if (part.name) out.toolNames.push(part.name);
        }
      }
    }
    if (type === 'tool_call' || type === 'tool_use') out.toolCalls += 1;
  }
  return out;
}

export async function runNative({ campaign, task, worktree, model, effort, logDir }) {
  const { home, user } = await prepareAntigravityHome(campaign);
  const args = ['--print', '--output-format', 'stream-json'];
  if (task.permission === 'read-only') args.push('--mode', 'plan');
  else if (task.permission === 'file-edits') args.push('--mode', 'accept-edits');
  else args.push('--dangerously-skip-permissions');
  if (model) args.push('--model', model);
  if (effort) args.push('--effort', effort);
  args.push(task.prompt);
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
