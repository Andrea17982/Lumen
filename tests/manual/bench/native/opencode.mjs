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

// The native session id OpenCode prints in its JSON events.
export function sessionOf(text) {
  return String(text).match(/"sessionID"\s*:\s*"(ses_[A-Za-z0-9]+)"/)?.[1] ?? null;
}

// Multi-turn tasks resume the same native session with `--session`, as a user would.
export async function runNative({ task, worktree, model, effort, logDir }) {
  const turns = Array.isArray(task.turns) && task.turns.length ? task.turns.map((t) => t.text ?? t.prompt ?? '') : [task.prompt];
  const out = {
    finalText: '',
    usage: { input: 0, cacheRead: 0, cacheWrite: 0, output: 0, costUsd: null, uncached: 0 },
    toolCalls: 0,
    assistantMessages: 0,
    toolNames: [],
    errors: [],
    exitCode: 0,
    timedOut: false,
    wallMs: 0,
    stderr: '',
    stdout: '',
  };
  let session = null;
  for (const prompt of turns) {
    const args = ['--standalone', 'run', '--format', 'json'];
    if (task.permission === 'read-only') {
      args.push('--agent', 'plan');
    } else {
      args.push('--auto');
    }
    const selected = model && effort && !model.includes('#') ? `${model}#${effort}` : model;
    if (selected) args.push('--model', selected);
    if (session) args.push('--session', session);
    const r = await runCommand(command(), args, {
      cwd: worktree,
      input: prompt,
      timeoutMs: (task.timeoutSeconds ?? 900) * 1000,
      shell: process.platform === 'win32',
      maxCapture: 32 * 1024 * 1024,
      env: baseEnv({ LUMEN_BENCH: '1' }),
    });
    const parsed = parseOpenCode(r.stdout);
    const next = sessionOf(r.stdout);
    if (session && next && next !== session) out.errors.push(`OpenCode started session ${next} instead of resuming ${session}`);
    session ??= next;
    out.finalText = parsed.finalText;
    for (const key of ['input', 'cacheRead', 'cacheWrite', 'output', 'uncached']) out.usage[key] += parsed.usage[key] ?? 0;
    out.toolCalls += parsed.toolCalls;
    out.assistantMessages += parsed.assistantMessages;
    out.toolNames.push(...parsed.toolNames);
    out.errors.push(...parsed.errors);
    out.wallMs += r.durationMs;
    out.stderr += r.stderr;
    out.stdout += r.stdout;
    out.exitCode = r.code;
    out.timedOut = r.timedOut;
    if (r.code !== 0 || r.timedOut || parsed.errors.length) break;
    if (turns.length > 1 && !session) {
      out.errors.push('OpenCode printed no session id; the next turn cannot resume');
      break;
    }
  }
  return out;
}
