import { useEffect, useRef, useState } from 'react';
import { Button, ConfirmDialog, Segmented, Select, Switch } from '../../design/components';
import { styles, type Appearance } from '../../design/appearance';
import type { ThemePreference } from '../../design/theme';
import { useT } from '../../i18n';
import { useSyncClient } from '../../sync/react';
import { Intelligence, type IntelligenceSettings } from './Intelligence';
import s from './Settings.module.css';

/** The daemon's settings as it stores them. The client changes only the fields it shows. */
export type AppSettings = Record<string, unknown> & IntelligenceSettings & { codeMode: 'off' | 'auto' | 'on'; openAtLogin: boolean; closeToTray: boolean; confirmAuto?: boolean; leanReplies?: boolean; compactShell?: boolean; autoAnswers?: boolean; autoPeers?: string[]; codeModeChosen?: boolean };
export type Language = 'system' | 'en' | 'it';

/** Reads the daemon's settings and saves a change merged into the latest copy. */
function useAppSettings() {
  const sync = useSyncClient();
  const [value, setValue] = useState<AppSettings | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [saved, setSaved] = useState(false);
  useEffect(() => {
    sync.call<AppSettings>('get_settings').then(setValue, (e) => setError(String(e)));
  }, [sync]);
  // One save at a time: two quick toggles both merged into the same copy would lose one.
  const queue = useRef<Promise<void>>(Promise.resolve());
  function run(command: string, change?: Partial<AppSettings>) {
    const next = queue.current.then(() => runNow(command, change));
    queue.current = next;
    return next;
  }
  async function runNow(command: string, change?: Partial<AppSettings>) {
    setSaved(false);
    setError(null);
    try {
      const latest = await sync.call<AppSettings>('get_settings');
      setValue(await sync.call<AppSettings>(command, change ? { value: { ...latest, ...change } } : {}));
      setSaved(true);
    } catch (e) {
      setError(String(e));
    }
  }
  return { value, error, saved, save: (change: Partial<AppSettings>) => run('save_settings', change), reset: () => run('reset_settings') };
}

export interface Preferences {
  appearance: Appearance;
  setAppearance: (next: Partial<Appearance>) => void;
  language: Language;
  setLanguage: (next: Language) => void;
}

export function AppearanceFields({ preferences }: { preferences: Pick<Preferences, 'appearance' | 'setAppearance' | 'language' | 'setLanguage'> }) {
  const t = useT();
  const { appearance, setAppearance, language, setLanguage } = preferences;
  return (
    <>
      <Select label={t.languageLabel} value={language} options={[{ id: 'system', label: t.general.systemLanguage }, { id: 'en', label: t.language.en }, { id: 'it', label: t.language.it }]} onChange={setLanguage} />
      <Segmented label={t.styleLabel} value={appearance.style} options={styles.map((id) => ({ id, label: t.styles[id] }))} onChange={(style) => setAppearance({ style })} />
      <Segmented<ThemePreference> label={t.themeLabel} value={appearance.theme} options={(['system', 'light', 'dark'] as const).map((id) => ({ id, label: t.theme[id] }))} onChange={(theme) => setAppearance({ theme })} />
    </>
  );
}

/**
 * The few choices Lumen asks for. Everything else has a default that just works; the daemon keeps
 * the rest of its settings as they are.
 */
export function General({ preferences }: { preferences: Preferences }) {
  const t = useT();
  const { value, error, saved, save, reset } = useAppSettings();
  return (
    <div className={s.section}>
      <div className={s.option}>
        <div className={s.fields}>
          <AppearanceFields preferences={preferences} />
        </div>
      </div>
      {value && (
        <>
          <div className={s.option}>
            <Switch isSelected={value.confirmAuto !== false} onChange={(confirmAuto) => void save({ confirmAuto })}>
              <span className={s.switchText}>
                {t.general.confirmAuto}
                <small>{t.general.confirmAutoHelp}</small>
              </span>
            </Switch>
            <LearnedChoices />
            <Intelligence value={value} save={save} />
          </div>
          <div className={s.option}>
            <Switch isSelected={value.openAtLogin} onChange={(openAtLogin) => void save({ openAtLogin })}>
              {t.general.openAtLogin}
            </Switch>
            <Switch isSelected={value.closeToTray} onChange={(closeToTray) => void save({ closeToTray })}>
              <span className={s.switchText}>
                {t.general.tray}
                <small>{t.general.trayHelp}</small>
              </span>
            </Switch>
          </div>
          <div>
            <ConfirmDialog trigger={<Button variant="plain">{t.general.reset}</Button>} title={t.general.resetTitle} body={t.general.resetBody} confirmLabel={t.general.reset} cancelLabel={t.cancel} onConfirm={() => void reset()} />
          </div>
        </>
      )}
      <p className={s.status} role="status">
        {saved ? t.general.saved : ''}
      </p>
      {error && (
        <p className={s.error} role="alert">
          {error}
        </p>
      )}
      <About />
    </div>
  );
}

/** How agents work: each switch trades output, tokens or interruptions. */
export function Optimization() {
  const t = useT();
  const { value, error, saved, save } = useAppSettings();
  const options = value && [
    { label: t.general.leanReplies, help: t.general.leanRepliesHelp, on: value.leanReplies !== false, change: (leanReplies: boolean) => ({ leanReplies }) },
    { label: t.general.compactShell, help: t.general.compactShellHelp, on: value.compactShell !== false, change: (compactShell: boolean) => ({ compactShell }) },
    { label: t.general.codeMode, help: t.general.codeModeHelp, on: value.codeMode !== 'off', change: (on: boolean) => ({ codeMode: on ? ('auto' as const) : ('off' as const), codeModeChosen: true }) },
    { label: t.general.autoAnswers, help: t.general.autoAnswersHelp, on: value.autoAnswers !== false, change: (autoAnswers: boolean) => ({ autoAnswers }) },
  ];
  return (
    <div className={s.section}>
      {options && (
        <div className={s.option}>
          {options.map((o) => (
            <Switch key={o.label} isSelected={o.on} onChange={(on) => void save(o.change(on))}>
              <span className={s.switchText}>
                {o.label}
                <small>{o.help}</small>
              </span>
            </Switch>
          ))}
        </div>
      )}
      <p className={s.status} role="status">
        {saved ? t.general.saved : ''}
      </p>
      {error && (
        <p className={s.error} role="alert">
          {error}
        </p>
      )}
    </div>
  );
}

/** How many Auto choices Lumen remembers, and a way to forget them. */
function LearnedChoices() {
  const t = useT();
  const sync = useSyncClient();
  const [count, setCount] = useState<number | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    sync.call<number>('auto_choices_count').then((n) => { if (live) setCount(n); }, (e) => { if (live) setError(String(e)); });
    return () => { live = false; };
  }, [sync]);
  if (!count && !error) return null;
  return (
    <>
    {error && <p className={s.error} role="alert">{error}</p>}
    {!!count && <p className={s.status}>
      {t.general.learned(count)}{' '}
      <ConfirmDialog
        trigger={<Button variant="plain">{t.general.forget}</Button>}
        title={t.general.forgetTitle}
        body={t.general.forgetBody}
        confirmLabel={t.general.forget}
        cancelLabel={t.cancel}
        danger
        onConfirm={() => {
          setError(null);
          void sync.call('reset_auto_choices').then(() => setCount(0), (e) => setError(String(e)));
        }}
      />
    </p>}
    </>
  );
}

const AGENTS: [string, string][] = [
  ['claude', 'Claude Code'],
  ['gpt', 'Codex'],
  ['antigravity', 'Antigravity'],
  ['ollama', 'Ollama'],
];

function About() {
  const t = useT();
  const sync = useSyncClient();
  const [status, setStatus] = useState<{ version: string } | null>(null);
  const [found, setFound] = useState<Record<string, unknown> | null>(null);
  useEffect(() => {
    sync.call<{ version: string }>('__status').then(setStatus, () => {});
    sync.call<Record<string, unknown>>('diagnostics').then(setFound, () => {});
  }, [sync]);
  const agents = AGENTS.filter(([id]) => found?.[id] === true).map(([, name]) => name);
  return (
    <details className={s.about}>
      <summary>{t.general.about}</summary>
      <dl>
        {status && (
          <div>
            <dt>{t.general.version(status.version)}</dt>
          </div>
        )}
        {found && (
          <>
            <div>
              <dt>{t.general.found}</dt>
              <dd>{agents.length ? agents.join(', ') : t.general.none}</dd>
            </div>
            <div>
              <dt>{t.general.dataFolder}</dt>
              <dd>
                <code>{String(found.dataDir ?? '')}</code>
              </dd>
            </div>
          </>
        )}
      </dl>
    </details>
  );
}
