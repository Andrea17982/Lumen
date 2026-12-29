import { useCallback, useEffect, useRef, useState } from 'react';
import { Badge, Button, ConfirmDialog, Menu, Select, Switch, TextField } from '../../design/components';
import { useLocale, useT } from '../../i18n';
import { formatDate, formatPercent, formatRelative, formatTime, languageTag } from '../../i18n/format';
import type { Account, AccountUsage, CliInfo, ModelInfo, Provider, SignIn } from '../../protocol/types';
import { useSyncClient, useSyncState } from '../../sync/react';
import s from './Settings.module.css';

export const providerName: Record<Provider, string> = {
  claude: 'Claude Code',
  gpt: 'Codex',
  antigravity: 'Antigravity',
  opencode: 'OpenCode',
  unleashedapi: 'UnleashedAPI',
  cursor: 'Cursor',
  droid: 'Droid',
  ollama: 'Ollama',
  anthropicapi: 'Anthropic API',
  openaiapi: 'OpenAI API',
  googleapi: 'Google API',
};
const providerOptions = (Object.keys(providerName) as Provider[]).map((id) => ({ id, label: providerName[id] }));
type ClaudeModels = { fable: boolean; mythos: boolean };
export type ClaudeModelsRequest = { account: Account; value: ClaudeModels | null };
const cliName: Record<string, string> = {
  'claude-cli': 'Claude Code',
  'codex-cli': 'Codex',
  'antigravity-cli': 'Antigravity',
  'opencode-go': 'OpenCode Go',
};
const isApi = (p: Provider) => p.endsWith('api');
/** CLI agents that sign in through their official app; Ollama runs locally and APIs use a key. */
const signsIn = (p: Provider) => !isApi(p) && p !== 'ollama';
const ACTIVE = ['starting', 'browser', 'code', 'checking'];
/** A one-year Claude sign-in is flagged this long before it ends. */
const SIGN_IN_NOTICE = 14 * 24 * 60 * 60_000;
interface Health {
  accountId: string;
  state: string;
  until: number | null;
}
/**
 * The agents Lumen may use. Each one signs in through its official app; quota comes from what
 * that app reports, and is shown as missing when it reported nothing, never as zero.
 */
export function Accounts() {
  const t = useT();
  const sync = useSyncClient();
  const accounts = useSyncState((st) => st.accounts);
  const usage = useSyncState((st) => st.usage);
  const [health, setHealth] = useState<Health[]>([]);
  const [adding, setAdding] = useState(false);
  const [fresh, setFresh] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [requests, setRequests] = useState<ClaudeModelsRequest[]>([]);
  const openClaudeModels = useCallback(async (account: Account, userInitiated: boolean) => {
    try {
      const value = await sync.call<ClaudeModels | null>('get_claude_models', { id: account.id });
      if (userInitiated || !value) setRequests((current) => current.some((r) => r.account.id === account.id) ? current : [...current, { account, value }]);
      return true;
    } catch (e) {
      setError(String(e));
      return false;
    }
  }, [sync]);

  useEffect(() => {
    sync.call<Health[]>('provider_health').then(setHealth, () => {});
  }, [sync, accounts]);

  return (
    <div className={s.section}>
      <p className={s.intro}>{t.accounts.intro}</p>
      {accounts.length === 0 && <p className={s.quiet}>{t.accounts.none}</p>}
      <ul className={s.cards}>
        {accounts.map((a) => (
          <AccountCard key={a.id} account={a} signInNow={a.id === fresh} usage={usage.find((u) => u.accountId === a.id)} health={health.find((h) => h.accountId === a.id)} onError={setError} openClaudeModels={openClaudeModels} />
        ))}
      </ul>
      <div>
        <Button variant="secondary" icon="plus" onPress={() => setAdding(true)}>
          {t.accounts.add}
        </Button>
      </div>
      {error && (
        <p className={s.error} role="alert">
          {error}
        </p>
      )}
      <AddAccount
        open={adding}
        onClose={() => setAdding(false)}
        onAdd={async (name, provider) => {
          setError(null);
          try {
            const account = await sync.call<Account>('add_account', {
              name,
              provider,
            });
            // It just works: a CLI account goes straight to its official sign-in.
            if (signsIn(provider)) setFresh(account.id);
            await sync.loadAccounts();
          } catch (e) {
            setError(String(e));
          }
        }}
      />
      {requests[0] && !adding && <ClaudeModelDialog key={requests[0].account.id} request={requests[0]} onClose={() => setRequests((current) => current.slice(1))} />}
    </div>
  );
}

const USAGE_FRESH_MS = 5 * 60_000;

function AccountCard({ account, signInNow, usage, health, onError, openClaudeModels }: { account: Account; signInNow: boolean; usage?: AccountUsage; health?: Health; onError: (e: string) => void; openClaudeModels: (account: Account, userInitiated: boolean) => Promise<boolean> }) {
  const t = useT();
  const locale = useLocale();
  const sync = useSyncClient();
  // 'unknown': the check itself failed (network, a busy app); never shown as a sign-out.
  const [status, setStatus] = useState<boolean | 'unknown' | null>(null);
  const [checking, setChecking] = useState(false);
  const [dialog, setDialog] = useState<'rename' | 'remove' | null>(null);
  const [name, setName] = useState(account.name);
  const [cli, setCli] = useState<CliInfo | null>(null);
  const [signing, setSigning] = useState(false);
  const [terminal, setTerminal] = useState(false);
  const [terminalTimedOut, setTerminalTimedOut] = useState(false);
  // Why the last check could not tell, in the daemon's own words.
  const [unverified, setUnverified] = useState<string | null>(null);
  // Only the newest status request may set the badge: a slow, older one must not overwrite it.
  const statusRequest = useRef(0);
  const checkedModels = useRef(false);
  const api = isApi(account.provider);
  const prepaid = account.provider === 'unleashedapi';
  const hasQuota = prepaid || (!api && account.provider !== 'ollama');
  const emergencyModel = prepaid || account.provider === 'opencode';
  const cliAgent = signsIn(account.provider);

  async function askStatus() {
    const request = ++statusRequest.current;
    try {
      const signedIn = await sync.call<boolean>('account_status', { id: account.id });
      if (request !== statusRequest.current) return;
      setStatus(signedIn);
      setUnverified(null);
    } catch (e) {
      if (request !== statusRequest.current) return;
      setStatus('unknown');
      setUnverified(String(e));
    }
  }

  async function check() {
    setChecking(true);
    try {
      await askStatus();
      await Promise.all([
        // A sign-in may have changed the CLI's version or how long the account stays signed in.
        cliAgent ? sync.call<CliInfo>('account_cli', { id: account.id }).then(setCli, () => {}) : null,
        hasQuota ? sync.call('refresh_usage', { id: account.id }).catch(() => {}) : null,
      ]);
      await sync.loadAccounts();
    } catch (e) {
      onError(String(e));
    } finally {
      setChecking(false);
    }
  }
  useEffect(() => {
    void askStatus();
    // Codex, OpenCode and Antigravity report quota only when asked: read it when the card opens,
    // so the bars show today's figures and not the ones from the last Check.
    // Figures read a moment ago are not read again, so going back and forth starts no CLI.
    const stale = !usage || Date.now() - usage.updatedAt > USAGE_FRESH_MS;
    if (stale && hasQuota && account.provider !== 'claude') {
      // A failed read leaves the last figures with their date; Check shows the error.
      sync
        .call('refresh_usage', { id: account.id })
        .then(() => sync.loadAccounts())
        .catch(() => {});
    }
    // A reply for a previous account must not land on this one.
    return () => {
      statusRequest.current++;
    };
    // askStatus reads only sync and account.id.
  }, [sync, account.id]);
  useEffect(() => {
    if (!cliAgent) return;
    sync.call<CliInfo>('account_cli', { id: account.id }).then(setCli, () => {});
    // A sign-in started earlier (before leaving Settings) is shown again.
    sync.call<SignIn | null>('login_state', { id: account.id }).then((st) => st && ACTIVE.includes(st.phase) && setSigning(true), () => {});
  }, [sync, account.id, cliAgent]);

  // The terminal sign-in ends outside Lumen: check every few seconds until it is done.
  useEffect(() => {
    if (!terminal) return;
    setTerminalTimedOut(false);
    const started = Date.now();
    let live = true;
    let timer: ReturnType<typeof setTimeout>;
    // One check at a time: each one runs the CLI.
    const poll = () => {
      if (Date.now() - started > TERMINAL_WAIT) {
        setTerminal(false);
        setTerminalTimedOut(true);
        return;
      }
      sync
        .call<boolean>('account_status', { id: account.id })
        .then((ok) => {
          if (!live || !ok) return;
          setTerminal(false);
          void check();
        }, () => {})
        .finally(() => {
          if (live) timer = setTimeout(poll, 3000);
        });
    };
    timer = setTimeout(poll, 3000);
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [terminal, sync, account.id]);

  async function signIn() {
    // Claude and Codex always sign in here: open at once, before a status check can open the models dialog.
    if (cli?.inAppSignIn ?? ['claude', 'gpt'].includes(account.provider)) return setSigning(true);
    try {
      const info = cli ?? await sync.call<CliInfo>('account_cli', { id: account.id });
      if (info.inAppSignIn) return setSigning(true);
      await sync.call('login_account', { id: account.id });
      setTerminal(true);
    } catch (e) {
      onError(String(e));
    }
  }
  useEffect(() => {
    if (signInNow) void signIn();
  }, [signInNow]);
  useEffect(() => {
    if (account.provider !== 'claude' || status !== true || checking || signing || checkedModels.current) return;
    checkedModels.current = true;
    void openClaudeModels(account, false).then((ok) => { checkedModels.current = ok; });
  }, [account, status, checking, signing, openClaudeModels]);

  const resting = health?.state === 'cooldown' && health.until ? health.until : null;
  return (
    <li className={s.card} aria-label={`${account.name}, ${providerName[account.provider]}`}>
      <div className={s.cardHead}>
        <div className={s.cardTitle}>
          <strong>{account.name}</strong>
          <span>{cli?.version ? `${providerName[account.provider]} · ${cli.version}` : providerName[account.provider]}</span>
        </div>
        {status === null || checking ? (
          <Badge>{t.accounts.checking}</Badge>
        ) : status === 'unknown' ? (
          <Badge>{t.accounts.unverified}</Badge>
        ) : status ? (
          <Badge tone="success">{account.provider === 'droid' ? t.accounts.savedProfile : t.accounts.connected}</Badge>
        ) : (
          <Badge tone="warning">{t.accounts.notConnected}</Badge>
        )}
        <Menu
          label={t.moreActions}
          items={[
            ...(cliAgent ? [{ id: 'signin', label: t.accounts.signInAgain }] : []),
            ...(account.provider === 'claude' ? [{ id: 'claude-models', label: t.accounts.claudeModels }] : []),
            { id: 'rename', label: t.accounts.rename },
            {
              id: 'remove',
              label: t.accounts.remove,
              danger: true,
              separatorBefore: true,
            },
          ]}
          onAction={(id) => {
            if (id === 'signin') void signIn();
            else if (id === 'claude-models') void openClaudeModels(account, true);
            else setDialog(id as 'rename' | 'remove');
          }}
        />
      </div>
      {cli && !cli.installed && <p className={s.help}>{t.accounts.cliMissing(providerName[account.provider])}</p>}
      {status === 'unknown' && !checking && (
        <p className={s.help}>
          {t.accounts.unverifiedHelp}
          {unverified && <span className={s.quiet}> {unverified}</span>}
        </p>
      )}
      {resting && <p className={s.quiet}>{t.accounts.resting(formatTime(locale, resting))}</p>}
      {account.provider === 'claude' && status === true && cli && <ClaudeSignInTerm until={cli.signedInUntil ?? null} />}
      {hasQuota && <Quota usage={usage} />}
      {account.provider === 'opencode' && <EmergencyModel account={account} onError={onError} />}
      {(emergencyModel || account.provider === 'antigravity') && <EmergencyOnly provider={account.provider} onError={onError} />}
      {account.provider === 'ollama' && <OllamaState />}
      {api && <ApiSettings account={account} onError={onError} onSaved={check} />}
      {signing && (
        <SignInFlow
          account={account}
          onFinished={() => void check()}
          onClose={() => setSigning(false)}
        />
      )}
      {!signing && (
        <div className={s.actions}>
          {cliAgent && status !== true && status !== null && cli?.installed !== false && (
            <Button variant="primary" isDisabled={terminal} onPress={() => void signIn()}>
              {t.accounts.signIn}
            </Button>
          )}
          <Button variant="secondary" isDisabled={checking} onPress={() => void check()}>
            {t.accounts.check}
          </Button>
        </div>
      )}
      {terminal ? (
        <p className={s.help} role="status">
          {t.accounts.waitingTerminal}
        </p>
      ) : terminalTimedOut && !status ? (
        <p className={s.help} role="status">
          {t.accounts.terminalTimedOut}
        </p>
      ) : (
        cliAgent && !status && !signing && cli?.inAppSignIn === false && <p className={s.help}>{t.accounts.signInHelp}</p>
      )}
      <ConfirmDialog
        isOpen={dialog === 'rename'}
        onOpenChange={(o) => !o && setDialog(null)}
        title={t.accounts.rename}
        body={<TextField label={t.accounts.name} value={name} onChange={setName} />}
        confirmLabel={t.accounts.save}
        cancelLabel={t.cancel}
        onConfirm={() =>
          sync.call('rename_account', { id: account.id, name: name.trim() }).then(
            () => sync.loadAccounts(),
            (e) => onError(String(e)),
          )
        }
      />
      <ConfirmDialog
        isOpen={dialog === 'remove'}
        onOpenChange={(o) => !o && setDialog(null)}
        title={t.accounts.removeTitle(account.name)}
        body={t.accounts.removeBody}
        confirmLabel={t.accounts.remove}
        cancelLabel={t.cancel}
        danger
        onConfirm={() =>
          sync.call('remove_account', { id: account.id }).then(
            () => sync.loadAccounts(),
            (e) => onError(String(e)),
          )
        }
      />
    </li>
  );
}

export function ClaudeModelDialog({ request, onClose }: { request: ClaudeModelsRequest; onClose: () => void }) {
  const t = useT();
  const sync = useSyncClient();
  const [value, setValue] = useState<ClaudeModels>(request.value ?? { fable: false, mythos: false });
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  return <ConfirmDialog
    isOpen
    onOpenChange={(open) => {
      if (open || saving) return;
      // Asked once: closing the first question keeps both models off, and the account menu
      // still changes it. If that answer cannot be saved, the question simply comes back.
      if (!request.value) void sync.call('set_claude_models', { id: request.account.id, value: { fable: false, mythos: false } }).catch(() => {});
      onClose();
    }}
    title={t.accounts.claudeModelsFor(request.account.name)}
    body={<div className={s.fields}>
      <p className={s.help}>{t.accounts.claudeModelsHelp}</p>
      <Switch isDisabled={saving} isSelected={value.fable} onChange={(fable) => setValue((current) => ({ ...current, fable }))}>{t.accounts.includeFable}</Switch>
      <Switch isDisabled={saving} isSelected={value.mythos} onChange={(mythos) => setValue((current) => ({ ...current, mythos }))}>{t.accounts.includeMythos}</Switch>
      {error && <p className={s.error} role="alert">{error}</p>}
    </div>}
    confirmLabel={t.accounts.save}
    cancelLabel={t.cancel}
    closeOnConfirm={false}
    isConfirmDisabled={saving}
    onConfirm={() => {
      setSaving(true);
      setError(null);
      void sync.call('set_claude_models', { id: request.account.id, value }).then(onClose, (e) => {
        setSaving(false);
        setError(String(e));
      });
    }}
  />;
}

const TERMINAL_WAIT = 10 * 60_000;

/** How long Claude Code stays signed in: Lumen's one-year sign-in, or a quiet hint to make one. */
function ClaudeSignInTerm({ until }: { until: number | null }) {
  const t = useT();
  const locale = useLocale();
  if (until === null) return <p className={s.quiet}>{t.accounts.longSignInHint}</p>;
  const remaining = until - Date.now();
  if (remaining <= 0) return <p className={s.help}>{t.accounts.signInEnded}</p>;
  if (remaining < SIGN_IN_NOTICE) return <p className={s.help}>{t.accounts.signInEnding(formatDate(locale, until))}</p>;
  return <p className={s.quiet}>{t.accounts.signedInUntil(formatDate(locale, until))}</p>;
}
/** Polls in a row with no answer or no flow before the sign-in counts as lost. */
const LOST_AFTER = 5;

/**
 * The official CLI's sign-in without a terminal: the CLI opens the provider's page, and for
 * Claude Code the user pastes back the code that page shows. The daemon passes the code to the
 * CLI and checks the result; nothing here keeps it.
 */
export function SignInFlow({ account, onFinished, onClose }: { account: Account; onFinished: () => void; onClose: () => void }) {
  const t = useT();
  const sync = useSyncClient();
  const [state, setState] = useState<SignIn | null>(null);
  const [code, setCode] = useState('');
  const [error, setError] = useState<string | null>(null);
  // Bumped when the code is sent: a poll answered before that must not bring the code field back.
  const codeSent = useRef(0);
  const start = () => {
    setError(null);
    setCode('');
    sync.call<SignIn>('login_start', { id: account.id }).then(setState, (e) => setError(String(e)));
  };
  useEffect(start, [sync, account.id]);
  const active = state !== null && ACTIVE.includes(state.phase);
  useEffect(() => {
    if (!active) return;
    let live = true;
    let misses = 0;
    let timer: ReturnType<typeof setTimeout>;
    const poll = () => {
      const sent = codeSent.current;
      sync
        .call<SignIn | null>('login_state', { id: account.id })
        .then(
          (st) => {
            if (!live || sent !== codeSent.current) return;
            // No flow in the service (it restarted): say so instead of waiting forever.
            if (!st) return void (++misses >= LOST_AFTER && setError(t.accounts.signInLost));
            misses = 0;
            setState(st);
            // Confirmed by the CLI: the card shows Connected, and the flow closes.
            if (st.phase === 'done') {
              onFinished();
              onClose();
            }
          },
          () => {
            if (live && ++misses >= LOST_AFTER) setError(t.accounts.signInLost);
          },
        )
        .finally(() => {
          if (live && misses < LOST_AFTER) timer = setTimeout(poll, 1000);
        });
    };
    timer = setTimeout(poll, 1000);
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [active, sync, account.id]);
  const go = account.provider === 'opencode';
  const phase = state?.phase ?? 'starting';
  useEffect(() => { if (phase !== 'code' || error) setCode(''); }, [phase, error]);
  const reason = state?.message;
  const detail = reason === 'go-login' ? t.accounts.goLoginFailed
    : reason === 'droid-input' ? t.accounts.droidInputFailed
    : reason === 'droid-login' ? t.accounts.droidLoginFailed
    : reason === 'cli-login' ? t.accounts.cliLoginFailed : reason;
  const text =
    phase === 'browser' ? t.accounts.finishInBrowser
    : phase === 'code' ? (go ? t.accounts.goKeyHelp : t.accounts.pasteCode)
    : phase === 'checking' ? t.accounts.verifying
    : phase === 'done' ? t.accounts.signedIn
    : phase === 'failed' ? t.accounts.signInFailed(detail ?? null)
    : phase === 'cancelled' ? t.accounts.signInCancelled
    : t.accounts.signingIn;
  return (
    <div className={s.api}>
      <p className={phase === 'failed' ? s.error : s.quiet} role="status">
        {error ?? text}
      </p>
      {phase === 'code' && (
        <form
          className={s.row}
          onSubmit={(e) => {
            e.preventDefault();
            const value = code;
            setCode('');
            sync.call('login_code', { id: account.id, code: value }).then(
              () => {
                codeSent.current += 1;
                setState((st) => (st ? { ...st, phase: 'checking' } : st));
              },
              (err) => setError(String(err)),
            );
          }}
        >
          <TextField
            type={go ? 'password' : 'text'}
            label={go ? t.accounts.goKey : t.accounts.code}
            autoComplete="off" value={code} onChange={setCode}
          />
          <Button variant="primary" type="submit" isDisabled={!code.trim()}>
            {t.accounts.continue}
          </Button>
        </form>
      )}
      <div className={s.actions}>
        {active && state?.hasLink && (
          <Button variant="secondary" onPress={() => sync.call('open_login_url', { id: account.id }).catch((e) => setError(String(e)))}>
            {t.accounts.openPage}
          </Button>
        )}
        {(phase === 'failed' || phase === 'cancelled' || error) && (
          <Button variant="primary" onPress={start}>
            {t.accounts.tryAgain}
          </Button>
        )}
        {/* Always ends the CLI too: after an error it may still be waiting for the code. */}
        <Button
          variant="secondary"
          onPress={() => sync.call('login_cancel', { id: account.id }).then(onClose, (e) => (active && !error ? setError(String(e)) : onClose()))}
        >
          {t.cancel}
        </Button>
      </div>
    </div>
  );
}

/** The one model Auto uses when Claude and ChatGPT are out of quota, or none for the curated tiers. */
function EmergencyModel({ account, onError }: { account: Account; onError: (e: string) => void }) {
  const t = useT();
  const sync = useSyncClient();
  const [models, setModels] = useState<ModelInfo[] | null>(null);
  const [pinned, setPinned] = useState('');
  useEffect(() => {
    sync.call<ModelInfo[]>('list_models', { id: account.id }).then(setModels, (error) => onError(String(error)));
    sync.call<Record<string, unknown>>('get_settings').then(
      (value) => setPinned(((value.emergencyModels ?? {}) as Record<string, string>)[account.provider] ?? ''),
      () => {},
    );
  }, [sync, account.id, account.provider]);
  if (!models || (models.length === 0 && !pinned)) return null;
  const available = models.filter((m) => !m.description.includes('console credit'));
  const missing = pinned !== '' && !available.some((m) => m.id === pinned);
  const options = [
    { id: '', label: t.accounts.emergencyAuto },
    ...(missing ? [{ id: pinned, label: pinned }] : []),
    ...available.map((m) => ({ id: m.id, label: m.name })),
  ];
  return (
    <>
      <Select
        label={t.accounts.emergencyModel}
        value={pinned}
        options={options}
        onChange={(id) => {
          setPinned(id);
          sync.call<Record<string, unknown>>('get_settings').then(async (value) => {
            const map = { ...((value.emergencyModels ?? {}) as Record<string, string>) };
            if (id) map[account.provider] = id;
            else delete map[account.provider];
            await sync.call('save_settings', { value: { ...value, emergencyModels: map } });
          }).catch((e) => {
            setPinned(pinned);
            onError(String(e));
          });
        }}
      />
      {missing && <p role="alert" className={s.help}>{t.accounts.emergencyUnavailable}</p>}
      <p className={s.help}>{t.accounts.emergencyHelp}</p>
    </>
  );
}

/** Whether Auto keeps this agent for when Claude and ChatGPT cannot run. */
function EmergencyOnly({ provider, onError }: { provider: Provider; onError: (e: string) => void }) {
  const t = useT();
  const sync = useSyncClient();
  const [peers, setPeers] = useState<string[] | null>(null);
  useEffect(() => {
    sync.call<{ autoPeers?: string[] }>('get_settings').then((v) => setPeers(v.autoPeers ?? []), (e) => onError(String(e)));
  }, [sync, onError]);
  if (!peers) return null;
  return (
    <Switch
      isSelected={!peers.includes(provider)}
      onChange={(only) => {
        sync.call<{ autoPeers?: string[] }>('get_settings').then(async (value) => {
          const rest = (value.autoPeers ?? []).filter((p) => p !== provider);
          const next = only ? rest : [...rest, provider];
          await sync.call('save_settings', { value: { ...value, autoPeers: next } });
          setPeers(next);
        }).catch((e) => onError(String(e)));
      }}
    >
      <span className={s.switchText}>{t.accounts.emergencyOnly}<small>{t.accounts.emergencyOnlyHelp}</small></span>
    </Switch>
  );
}

/** One bar per window the CLI reported. Nothing reported shows as such, not as an empty bar. */
function Quota({ usage }: { usage?: AccountUsage }) {
  const t = useT();
  const locale = useLocale();
  if (!usage || usage.windows.length === 0) return <p className={s.quiet}>{t.accounts.notReported}</p>;
  return (
    <div className={s.quota}>
      {usage.windows.map((w, i) => {
        const label = t.accounts.windows[w.windowMinutes] ?? t.accounts.minutes(w.windowMinutes);
        // The window has reset since the CLI reported it: the old figure no longer applies.
        const expired = w.resetsAt > 0 && w.resetsAt <= Date.now();
        const used = expired ? 0 : Math.max(0, Math.min(100, w.usedPercent));
        return (
          <div key={i} className={s.window}>
            <div className={s.windowHead}>
              <span>{w.group ? `${w.group} · ${label}` : label}</span>
              <span>
                {w.resetsAt === 0 ? t.accounts.used(formatPercent(locale, used)) : expired ? t.accounts.wasReset(formatRelative(locale, w.resetsAt)) : `${t.accounts.used(formatPercent(locale, used))} · ${t.accounts.resets(formatRelative(locale, w.resetsAt))}`}
              </span>
            </div>
            <div className={s.bar} role="meter" aria-label={label} aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(used)} data-high={used >= 90 || undefined}>
              <span style={{ width: `${used}%` }} />
            </div>
          </div>
        );
      })}
      <p className={s.help}>{t.accounts.reported(cliName[usage.source] ?? usage.source, formatRelative(locale, usage.updatedAt))}</p>
    </div>
  );
}

function OllamaState() {
  const t = useT();
  const sync = useSyncClient();
  const [state, setState] = useState<{
    installed: boolean;
    running: boolean;
    models: unknown[];
  } | null>(null);
  useEffect(() => {
    sync.call<{ installed: boolean; running: boolean; models: unknown[] }>('ollama_status').then(setState, () => {});
  }, [sync]);
  if (!state) return null;
  return <p className={s.quiet}>{!state.installed ? t.accounts.ollamaMissing : !state.running ? t.accounts.ollamaStopped : t.accounts.ollamaModels(state.models.length)}</p>;
}

interface ApiConfig {
  model: string;
  autoEnabled: boolean;
  budgetUsd: number;
  inputPerMillion: number;
  outputPerMillion: number;
  maxOutputTokens: number;
  ratesConfirmed: boolean;
}
interface ApiState {
  config: ApiConfig;
  keySaved: boolean;
  spentUsd: number;
}
const amount = (v: string) => Number(v.replace(',', '.'));
const field = (n: number) => (n ? String(n) : '');

/**
 * The key is write-only: it goes to the keychain and never comes back to the page. Lumen reserves
 * the cost of each request before sending it, so it needs the model's rates and a budget first.
 */
function ApiSettings({ account, onError, onSaved }: { account: Account; onError: (e: string) => void; onSaved: () => void }) {
  const t = useT();
  const locale = useLocale();
  const sync = useSyncClient();
  const [revision, setRevision] = useState(0);
  const [state, setState] = useState<ApiState | null>(null);
  const [key, setKey] = useState('');
  const [form, setForm] = useState({
    model: '',
    input: '',
    output: '',
    budget: '',
    cap: '8192',
    confirmed: false,
  });
  const [saved, setSaved] = useState(false);
  const load = () =>
    sync.call<ApiState>('get_api_settings', { id: account.id }).then(
      (st) => {
        setState(st);
        const c = st.config;
        setForm({
          model: c.model,
          input: field(c.inputPerMillion),
          output: field(c.outputPerMillion),
          budget: field(c.budgetUsd),
          cap: String(c.maxOutputTokens || 8192),
          confirmed: c.ratesConfirmed,
        });
      },
      (e) => onError(String(e)),
    );
  useEffect(() => {
    void load();
  }, [account.id]);
  if (!state) return null;
  const save = (config: Partial<ApiConfig>) =>
    sync
      .call('save_api_settings', {
        id: account.id,
        value: { ...state.config, ...config },
      })
      .then(
        () => load().then(() => true),
        (e) => {
          onError(String(e));
          return false;
        },
      );
  const money = new Intl.NumberFormat(languageTag(locale), {
    style: 'currency',
    currency: 'USD',
  });
  const set = (k: keyof typeof form) => (v: string | boolean) => {
    setSaved(false);
    setForm({ ...form, [k]: v });
  };
  const ready = state.keySaved && state.config.ratesConfirmed && state.config.budgetUsd > 0;
  return (
    <div className={s.api}>
      <form
        className={s.row}
        onSubmit={(e) => {
          e.preventDefault();
          const secret = key;
          setKey('');
          sync.call('save_api_key', { id: account.id, secret }).then(
            () => {
              setRevision((n) => n + 1);
              void load();
              onSaved();
            },
            (err) => onError(String(err)),
          );
        }}
      >
        <TextField label={t.accounts.key} type="password" autoComplete="off" value={key} onChange={setKey} description={state.keySaved ? t.accounts.keySaved : t.accounts.keyHelp} />
        <Button variant="secondary" type="submit" isDisabled={!key.trim()}>
          {t.accounts.saveKey}
        </Button>
      </form>
      {account.provider === 'unleashedapi' ? (
        <>
          <p className={s.help}>{t.accounts.unleashedHelp}</p>
          {state.keySaved && <EmergencyModel key={revision} account={account} onError={onError} />}
        </>
      ) : (
        <>
          <form
            className={s.api}
            onSubmit={(e) => {
              e.preventDefault();
              void save({
                model: form.model.trim(),
                inputPerMillion: amount(form.input),
                outputPerMillion: amount(form.output),
                budgetUsd: amount(form.budget),
                maxOutputTokens: Math.round(amount(form.cap)),
                ratesConfirmed: form.confirmed,
              }).then((ok) => setSaved(ok));
            }}
          >
            <TextField label={t.accounts.model} value={form.model} onChange={set('model')} description={t.accounts.modelHelp} />
            <div className={s.grid}>
              <TextField label={t.accounts.inputRate} value={form.input} onChange={set('input')} />
              <TextField label={t.accounts.outputRate} value={form.output} onChange={set('output')} />
              <TextField label={t.accounts.budget} value={form.budget} onChange={set('budget')} description={t.accounts.spent(money.format(state.spentUsd))} />
              <TextField label={t.accounts.outputCap} value={form.cap} onChange={set('cap')} />
            </div>
            <Switch isSelected={form.confirmed} onChange={set('confirmed')}>
              {t.accounts.ratesConfirmed}
            </Switch>
            <div className={s.actions}>
              <Button variant="secondary" type="submit" isDisabled={!form.model.trim() || !form.confirmed}>
                {t.accounts.saveModel}
              </Button>
              {saved && (
                <span className={s.quiet} role="status">
                  {t.accounts.saved}
                </span>
              )}
            </div>
          </form>
          <Switch isSelected={state.config.autoEnabled} isDisabled={!ready} onChange={(autoEnabled) => void save({ autoEnabled })}>
            <span className={s.switchText}>
              {t.accounts.autoUse}
              <small>{t.accounts.autoUseHelp}</small>
            </span>
          </Switch>
        </>
      )}
    </div>
  );
}

function AddAccount({ open, onClose, onAdd }: { open: boolean; onClose: () => void; onAdd: (name: string, provider: Provider) => Promise<void> }) {
  const t = useT();
  const [provider, setProvider] = useState<Provider>('claude');
  const [name, setName] = useState(providerName.claude);
  useEffect(() => {
    if (open) {
      setProvider('claude');
      setName(providerName.claude);
    }
  }, [open]);
  return (
    <ConfirmDialog
      isOpen={open}
      onOpenChange={(o) => !o && onClose()}
      title={t.accounts.addTitle}
      body={
        <div className={s.dialogFields}>
          <Select
            label={t.accounts.provider}
            value={provider}
            options={providerOptions}
            onChange={(p) => {
              // The name follows the agent until the user types one.
              if (name === providerName[provider]) setName(providerName[p]);
              setProvider(p);
            }}
          />
          <TextField label={t.accounts.name} value={name} onChange={setName} />
        </div>
      }
      confirmLabel={t.accounts.add}
      cancelLabel={t.cancel}
      onConfirm={() => void onAdd(name.trim() || providerName[provider], provider)}
    />
  );
}
