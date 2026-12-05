// Native Claude Code arm. It runs the installed CLI with the dedicated bench home
// (lib/homes.mjs), never the user's ~/.claude (which may route to a different billing
// path) and never a copy of a Lumen account.
import { mkdir } from 'node:fs/promises';
import path from 'node:path';
import { baseEnv, runCommand } from '../lib/exec.mjs';
import { benchHome, removeLegacyCopies } from '../lib/homes.mjs';
import { campaignResults } from '../lib/state.mjs';

function claudeCommand() {
  return process.platform === 'win32' ? 'claude.cmd' : 'claude';
}

function cleanEnv(extra = {}) {
  return baseEnv(extra);
}

async function authStatus(configDir) {
  const r = await runCommand(claudeCommand(), ['auth', 'status'], {
    env: cleanEnv({ CLAUDE_CONFIG_DIR: configDir }),
    timeoutMs: 30_000,
    shell: process.platform === 'win32',
  });
  if (r.code !== 0) return null;
  try {
    return JSON.parse(r.stdout.slice(r.stdout.indexOf('{')));
  } catch {
    return null;
  }
}

export async function findProHome() {
  return benchHome('claude');
}

export async function prepareClaudeHome(campaign) {
  // The bench home is used in place: a copy of an OAuth credential would rotate its refresh
  // token and revoke the original.
  const home = await findProHome();
  await removeLegacyCopies(campaignResults(campaign));
  const user = path.join(campaignResults(campaign), 'homes', 'claude-user');
  await mkdir(user, { recursive: true });
  const status = await authStatus(home);
  if (status?.authMethod !== 'claude.ai') {
    throw new Error(
      `The Claude bench home is not on the Claude subscription (auth=${status?.authMethod ?? 'unknown'}); refusing to run.`,
    );
  }
  return { home, user, status };
}

export function parseClaude(lines) {
  const out = {
    finalText: '',
    usage: { input: 0, cacheRead: 0, cacheWrite: 0, output: 0, costUsd: null },
    toolCalls: 0,
    assistantMessages: 0,
    toolNames: [],
    errors: [],
    sawResult: false,
    sessionId: null,
    model: null,
  };
  for (const line of String(lines).split('\n')) {
    if (!line.trim()) continue;
    let v;
    try {
      v = JSON.parse(line);
    } catch {
      continue;
    }
    if (v.session_id && !out.sessionId) out.sessionId = v.session_id;
    if (v.type === 'system' && v.subtype === 'init') {
      out.model = v.model ?? out.model;
    }
    if (v.type === 'assistant') {
      out.assistantMessages += 1;
      for (const part of v.message?.content ?? []) {
        if (part.type === 'tool_use') {
          out.toolCalls += 1;
          if (part.name) out.toolNames.push(part.name);
        }
      }
    }
    if (v.type === 'result') {
      out.sawResult = true;
      if (typeof v.result === 'string') out.finalText = v.result;
      if (v.is_error) out.errors.push(String(v.result ?? 'Claude reported an error'));
      const usage = v.usage ?? {};
      out.usage.input = Number(usage.input_tokens ?? 0);
      out.usage.uncached = Number(usage.input_tokens ?? 0);
      out.usage.cacheRead = Number(usage.cache_read_input_tokens ?? 0);
      out.usage.cacheWrite = Number(usage.cache_creation_input_tokens ?? 0);
      out.usage.output = Number(usage.output_tokens ?? 0);
      if (typeof v.total_cost_usd === 'number') out.usage.costUsd = v.total_cost_usd;
    }
  }
  return out;
}

export async function runNative({ campaign, task, worktree, model, effort, logDir }) {
  const { home, user } = await prepareClaudeHome(campaign);
  const permission =
    task.permission === 'read-only'
      ? 'plan'
      : task.permission === 'file-edits'
        ? 'acceptEdits'
        : 'bypassPermissions';
  const args = [
    '-p',
    '--output-format',
    'stream-json',
    '--verbose',
    '--permission-mode',
    permission,
  ];
  if (model) args.push('--model', model);
  if (effort) args.push('--effort', effort);
  const env = cleanEnv({
    CLAUDE_CONFIG_DIR: home,
    HOME: user,
    USERPROFILE: user,
    LUMEN_BENCH: '1',
  });
  const r = await runCommand(claudeCommand(), args, {
    cwd: worktree,
    env,
    input: task.prompt,
    timeoutMs: (task.timeoutSeconds ?? 900) * 1000,
    shell: process.platform === 'win32',
    maxCapture: 32 * 1024 * 1024,
  });
  const parsed = parseClaude(r.stdout);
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
