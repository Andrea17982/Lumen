// Quota guardrails. Budgets are expressed in runs, not tokens: subscriptions
// expose different windows and only some CLIs report them. A provider in pause
// is never entered by --resume.
export const DEFAULT_BUDGET = {
  claude: { maxRuns: 6, used: 0, remainingPct: 8, capPct: 4, note: 'metà del residuo dichiarato' },
  opencode: { maxRuns: 36, used: 0, note: 'condivide la quota con la sessione corrente' },
  antigravity: { maxRuns: 24, used: 0 },
  ollama: { maxRuns: 16, used: 0, note: 'locale, nessuna quota' },
  codex: { maxRuns: 0, used: 0, pausedQuota: true, note: 'quota settimanale esaurita' },
};

const QUOTA = /(rate[ -]?limit|usage limit|quota|429|resets? (?:at|in)|too many requests|insufficient (?:balance|credit)|credit balance)/i;
const AUTH = /(api_key_helper|not logged in|login required|authentication|unauthorized|401)/i;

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
  return QUOTA.test(String(text ?? ''));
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
