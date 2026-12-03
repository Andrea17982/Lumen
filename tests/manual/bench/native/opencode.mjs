// Native OpenCode arm. OpenCode has no per-account home in Lumen, so this uses
// the user's own configuration. --standalone keeps it away from the background
// service Lumen and this session may be using.
import { baseEnv, runCommand } from '../lib/exec.mjs';

function command() {
  return process.platform === 'win32' ? 'opencode.cmd' : 'opencode';
}

function numberOf(value) {
  const n = Number(value);
  return Number.isFinite(n) ? n : 0;
}

export function parseOpenCode(text) {
  const out = {
    finalText: '',
    usage: { input: 0, cacheRead: 0, cacheWrite: 0, output: 0, costUsd: null },
    toolCalls: 0,
    assistantMessages: 0,
    toolNames: [],
    errors: [],
  };
  const objects = [];
  for (const line of String(text).split('\n')) {
    if (!line.trim()) continue;
    try {
      objects.push(JSON.parse(line));
    } catch {
      // some versions print a final non-JSON line; keep it as text
    }
  }
  for (const v of objects) {
    const type = v.type ?? v.event ?? v.kind ?? '';
    if (typeof v.text === 'string') out.finalText = v.text;
    if (v.part?.text) out.finalText += v.part.text;
    if (v.message?.content) {
      for (const part of v.message.content) {
        if (part.type === 'text' && part.text) out.finalText += part.text;
        if (part.type === 'tool_use' || part.type === 'tool-invocation') {
          out.toolCalls += 1;
          if (part.name) out.toolNames.push(part.name);
        }
      }
    }
    if (/assistant|text|step_finish/i.test(String(type))) out.assistantMessages += 1;
    if (/tool/i.test(String(type)) && !/tool_result/i.test(String(type))) out.toolCalls += 1;
    const usage = v.usage ?? v.tokens ?? v.part?.tokens ?? v.step_finish?.usage ?? {};
    out.usage.input += numberOf(usage.input_tokens ?? usage.input ?? usage.prompt_tokens);
    out.usage.cacheRead += numberOf(
      usage.cache_read_input_tokens ?? usage.cached_input_tokens ?? usage.cache?.read,
    );
    out.usage.cacheWrite += numberOf(
      usage.cache_creation_input_tokens ?? usage.cache?.write,
    );
    out.usage.output += numberOf(usage.output_tokens ?? usage.output ?? usage.completion_tokens);
    if (typeof v.cost === 'number') out.usage.costUsd = (out.usage.costUsd ?? 0) + v.cost;
    if (v.error) out.errors.push(String(v.error.message ?? v.error));
    if (type === 'error' && !v.error) out.errors.push('OpenCode reported an error');
  }
  if (!out.finalText && objects.length === 0) out.finalText = String(text).trim();
  out.usage.uncached = out.usage.input;
  return out;
}

export async function runNative({ task, worktree, model, effort, logDir }) {
  const args = ['--standalone', 'run', '--format', 'json'];
  if (task.permission === 'read-only') {
    args.push('--agent', 'plan');
  } else {
    args.push('--auto');
  }
  const selected = model && effort && !model.includes('#') ? `${model}#${effort}` : model;
  if (selected) args.push('--model', selected);
  const r = await runCommand(command(), args, {
    cwd: worktree,
    input: task.prompt,
    timeoutMs: (task.timeoutSeconds ?? 900) * 1000,
    shell: process.platform === 'win32',
    maxCapture: 32 * 1024 * 1024,
    env: baseEnv({ LUMEN_BENCH: '1' }),
  });
  const parsed = parseOpenCode(r.stdout);
  return {
    ...parsed,
    exitCode: r.code,
    timedOut: r.timedOut,
    wallMs: r.durationMs,
    stderr: r.stderr,
    stdout: r.stdout,
  };
}
