// Quota guardrails. Budgets are expressed in runs, not tokens: subscriptions
// expose different windows and only some CLIs report them. A provider in pause
// is never entered by --resume.
export const DEFAULT_BUDGET = {
  claude: {
    maxRuns: 4,
    used: 0,
    remainingPct: 8,
    capPct: 4,
    note: 'metà del residuo dichiarato; sette giorni al 93% il 2026-12-01',
  },
  opencode: { maxRuns: 400, used: 0, note: 'macrotask 5: budget libero del proprietario (15/12/2026)' },
  antigravity: { maxRuns: 400, used: 0, note: 'macrotask 5: budget libero del proprietario (15/12/2026)' },
  ollama: { maxRuns: 16, used: 0, note: 'locale, nessuna quota' },
  codex: {
    maxRuns: 24,
    used: 0,
    note: 'quota settimanale ripristinata il 2026-12-03',
  },
};

const QUOTA =
  /(rate[ -]?limit|usage limit|quota (?:exhausted|exceeded|reached)|too many requests|insufficient (?:balance|credit)|credit balance|limit (?:reached|exceeded)|resets? (?:at|in) \d)/i;
const AUTH = /(api_key_helper|not logged in|login required|unauthorized|\b401\b|authentication failed|invalid api key|credentials (?:missing|expired)|please log in|sign in to)/i;

export function canRun(state, provider) {
  if (state.paused[provider]) return { ok: false, reason: `paused: ${state.paused[provider].reason}` };
  const budget = state.budget[provider];
  if (!budget) return { ok: false, reason: 'no budget for provider' };
  if (budget.pausedQuota) return { ok: false, reason: budget.note ?? 'paused quota' };
  if (budget.used >= budget.maxRuns) return { ok: false, reason: `budget exhausted (${budget.used}/${budget.maxRuns})` };
  return { ok: true };
}

export function reserve(state, provider) {
  const budget = state.budget[provider];
  if (!budget) throw new Error(`No budget for ${provider}`);
  budget.used += 1;
  return budget.used;
}

export function remaining(state, provider) {
  const budget = state.budget[provider];
  if (!budget) return 0;
  return Math.max(0, budget.maxRuns - budget.used);
}

export function quotaMessage(text) {
  const value = String(text ?? '');
  // Claude emits rate_limit_event warnings while still allowed. A warning is not a stop;
  // only a rejected/exceeded status is.
  if (
    /"status"\s*:\s*"allowed(?:_warning)?"/i.test(value) &&
    !/"status"\s*:\s*"(?:rejected|exceeded|error)"/i.test(value)
  ) {
    return false;
  }
  return QUOTA.test(value);
}

export function authMessage(text) {
  return AUTH.test(String(text ?? ''));
}

export function pauseReason({ text, exitCode, stderr, stdout }) {
  const all = `${text ?? ''}\n${stderr ?? ''}\n${stdout ?? ''}`;
  if (authMessage(all)) return { kind: 'auth', text: 'login o identità non valida' };
  if (quotaMessage(all)) return { kind: 'quota', text: 'quota o rate limit' };
  if (exitCode === 124) return { kind: 'timeout', text: 'timeout della corsa' };
  return null;
}
