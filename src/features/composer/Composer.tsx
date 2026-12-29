import { useEffect, useEffectEvent, useRef, useState, type ClipboardEvent, type DragEvent, type KeyboardEvent } from 'react';
import { Button, IconButton, ModelSelect, Select } from '../../design/components';
import { Icon } from '../../design/icons';
import { formatNumber } from '../../i18n/format';
import { daemonText, useLocale, useT } from '../../i18n';
import { isCancelled, isSessionActive, type AccessMode, type AutoPolicy, type ModelInfo, type RunOptions, type Session } from '../../protocol/types';
import { useSyncClient, useSyncState } from '../../sync/react';
import { visibleText } from '../attention/requests';
import { chooseAnother } from '../attention/AutoChoiceCard';
import { claudeModels } from './claudeModels';
import { IssueImport } from './IssueImport';
import s from './Composer.module.css';

const AUTO = 'auto';
const ACCESS: AccessMode[] = ['read-only', 'file-edits', 'autopilot', 'ask'];
const POLICIES: AutoPolicy[] = ['budget', 'default', 'quality'];
const POLICY_KEY = 'lumen.autoPolicy';
function rememberedPolicy(): AutoPolicy {
  try {
    const saved = localStorage.getItem(POLICY_KEY);
    return POLICIES.find((p) => p === saved) ?? 'default';
  } catch {
    return 'default';
  }
}
const MAX_IMAGE = 24 * 1024 * 1024;
// /every <interval> [HH:MM] <task>: the daemon parses the interval and the time.
const EVERY = /^\/every(?:\s+(\S+))?(?:\s+(\d{1,2}:\d{2})(?=\s))?(?:\s+([\s\S]+))?$/i;
type Queued = { id: string; text: string; starting: boolean };
type Health = { accountId: string; state: string };

type Draft = { text: string; attachments: string[] };
// Unsent messages per conversation, kept while the composer is not on screen (Settings, another
// conversation). Keyed by client, so nothing outlives the window's connection.
const drafts = new WeakMap<object, Map<string, Draft>>();

function useDraft(client: object, id: string) {
  let store = drafts.get(client);
  if (!store) drafts.set(client, (store = new Map()));
  const read = () => store.get(id) ?? { text: '', attachments: [] };
  const [draft, setDraft] = useState(read);
  // The store is written first: a send that fails after the composer closed still returns its text.
  const change = <K extends keyof Draft>(key: K) => (next: Draft[K] | ((current: Draft[K]) => Draft[K])) => {
    const current = read();
    const value = typeof next === 'function' ? next(current[key]) : next;
    store.set(id, { ...current, [key]: value });
    setDraft(store.get(id)!);
  };
  return { text: draft.text, setText: change('text'), attachments: draft.attachments, setAttachments: change('attachments') };
}

/**
 * Sends work to the daemon. Choices are run options for the next message; access mode belongs to
 * the session and is saved at once. Stop asks the daemon to cancel; "stopped" shows only when
 * the daemon reports it.
 */
export function Composer({ session, draft, continuation, onContinuationDone, pick, onPickDone, importing, onImportDone }: { session: Session; draft?: { text: string } | null; continuation?: string; onContinuationDone?: () => void; pick?: string; onPickDone?: () => void; importing?: boolean; onImportDone?: () => void }) {
  const t = useT();
  const locale = useLocale();
  const sync = useSyncClient();
  const blocked = useSyncState((st) => st.unconfirmed.some((u) => u.sessionId === session.id));
  const connected = useSyncState((st) => st.connection.state === 'connected');
  const { text, setText, attachments, setAttachments } = useDraft(sync, session.id);
  const [route, setRoute] = useState<string>(AUTO);
  const [health, setHealth] = useState<Health[] | null>(null);
  const [policy, setPolicyState] = useState<AutoPolicy>(rememberedPolicy);
  // The priority is a habit, not a per-message choice: Best quality stays chosen across
  // conversations and restarts, so a big task can still reach Orchestra.
  const setPolicy = (next: AutoPolicy) => {
    setPolicyState(next);
    try {
      localStorage.setItem(POLICY_KEY, next);
    } catch {
      // Storage can be unavailable; the choice then lasts for this window only.
    }
  };
  const accounts = useSyncState((st) => st.accounts);
  const [models, setModels] = useState<ModelInfo[]>([]);
  const [model, setModel] = useState<string | null>(null);
  const [effort, setEffort] = useState('');
  const [tokens, setTokens] = useState<number | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [sending, setSending] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [dragging, setDragging] = useState(false);
  const [queued, setQueued] = useState<Queued[]>([]);
  const [taking, setTaking] = useState<string>();
  const [queueing, setQueueing] = useState(false);
  const queueState = useSyncState((st) => st.messageQueue?.[session.id]);
  const form = useRef<HTMLFormElement>(null);
  const input = useRef<HTMLTextAreaElement>(null);
  const picker = useRef<HTMLInputElement>(null);
  // Stop is offered from the moment a message is sent: Auto may still be preparing the turn.
  const running = isSessionActive(session.status) || sending;
  // Choosing a model for a stopped reply (continuation) or instead of Auto's choice (pick).
  const choosing = continuation ?? pick;

  useEffect(() => {
    if (!connected) return;
    let live = true;
    sync.call<Queued[]>('queued_messages', { id: session.id }).then((items) => { if (live) setQueued(items); }, (e) => { if (live) setError(String(e)); });
    return () => { live = false; };
  }, [sync, connected, session.id, session.status, queueState]);

  // Text handed back by the conversation (after a rewind) replaces what is typed.
  useEffect(() => {
    if (!draft) return;
    setText(draft.text);
    input.current?.focus();
  }, [draft]);

  // A plugin panel's prompt.insert adds to what is typed; nothing is sent by itself.
  const insert = useSyncState((st) => st.insert);
  useEffect(() => {
    const text = insert ? sync.takeInsert() : null;
    if (text !== null) setText((current) => (current.trim() ? `${current}
${text}` : text));
  }, [sync, insert]);

  // Typing "/" offers the commands: the built-in /every and those of enabled plugins.
  const pluginCommands = useSyncState((st) => st.contributions.slashCommands);
  const slash = /^\/(\S*)$/.exec(text);
  const commands = slash
    ? [{ name: 'every', description: t.slash.every, prompt: '/every ' }, ...pluginCommands.map((c) => ({ name: c.name, description: visibleText(c.description), prompt: visibleText(c.prompt) }))].filter((c) => c.name.toLowerCase().startsWith(slash[1].toLowerCase()))
    : [];

  useEffect(() => {
    if (!choosing) return;
    let live = true;
    setRoute(AUTO);
    setHealth(null);
    setError(null);
    form.current?.querySelector<HTMLButtonElement>('[data-tour-target="agent"]')?.focus();
    sync.call<Health[]>('provider_health').then(
      (health) => { if (live) setHealth(health); },
      (e) => { if (live) setError(String(e)); },
    );
    return () => { live = false; };
  }, [sync, choosing]);

  const eligible = choosing
    ? accounts.filter((a) => health?.some((h) => h.accountId === a.id && h.state !== 'cooldown'))
    : accounts;
  const account = eligible.find((a) => a.id === route);
  // Instead of Auto's choice the user picks a model: Auto itself is not offered again.
  const firstEligible = pick ? eligible[0]?.id : undefined;
  useEffect(() => {
    if (firstEligible && route === AUTO) {
      setModels([]);
      setRoute(firstEligible);
    }
  }, [firstEligible, route]);
  // A pick answers one question: afterwards the composer is back on Auto, with the field focused.
  const picked = useRef(false);
  useEffect(() => {
    if (pick) {
      picked.current = true;
      return;
    }
    if (!picked.current) return;
    picked.current = false;
    setError(null);
    setModels([]);
    setRoute(AUTO);
    requestAnimationFrame(() => input.current?.focus());
  }, [pick]);
  const [reload, setReload] = useState(0);
  const [loadingModels, setLoadingModels] = useState(false);
  const requested = useRef(false);
  const preserve = useEffectEvent((list: ModelInfo[]) => {
    const selected = list.find((m) => m.id === model);
    if (!selected) {
      setNotice(t.composer.checkModel);
      return false;
    }
    setNotice(account?.provider === 'claude' ? t.composer.claudeRefreshed : t.composer.refreshed);
    if (effort && !selected.efforts.includes(effort)) setEffort(selected.defaultEffort ?? '');
    return true;
  });
  useEffect(() => {
    const refresh = requested.current && (account?.provider === 'gpt' || account?.provider === 'claude');
    requested.current = false;
    setLoadingModels(!!account);
    if (!account) return setModels([]);
    let live = true;
    sync.call<ModelInfo[]>('list_models', { id: account.id, workspace: session.workspace, refresh }).then(
      (rows) => {
        if (!live) return;
        const claude = account.provider === 'claude' ? claudeModels(rows) : undefined;
        const list = claude?.list ?? rows;
        setModels(list);
        if (refresh && preserve(list)) return;
        const named = list.find((m) => m.isDefault && m.id !== 'default');
        const chosen = named ?? list.find((m) => m.id === claude?.sonnet)
          ?? list.find((m) => m.id !== 'default') ?? list[0];
        setModel(chosen?.id ?? null);
        setEffort(chosen?.defaultEffort ?? '');
      },
      (e) => live && setError(String(e)),
    ).finally(() => { if (live) setLoadingModels(false); });
    return () => {
      live = false;
    };
  }, [sync, account, session.workspace, reload]);

  // The token estimate follows the text, after a short pause.
  useEffect(() => {
    if (!text.trim()) return setTokens(null);
    const id = setTimeout(() => sync.call<number>('count_tokens', { text }).then(setTokens, () => setTokens(null)), 300);
    return () => clearTimeout(id);
  }, [sync, text]);

  // Grow with the text up to a limit, like a native field.
  useEffect(() => {
    const el = input.current;
    if (!el) return;
    el.style.height = 'auto';
    el.style.height = `${Math.min(el.scrollHeight, 240)}px`;
  }, [text]);

  const current = models.find((m) => m.id === model);
  const ready = pick
    ? connected && !blocked && !!account && !!current
    : connected && !blocked && !queueing && (!!continuation || text.trim().length > 0) && (route === AUTO || (!!account && !!current));
  const canSend = ready && (!running || !!pick);

  async function send(queue = false) {
    if (pick) {
      if (!ready || sending || !account || !model) return;
      setSending(true);
      setError(null);
      try {
        await sync.answer(session.id, pick, chooseAnother({ accountId: account.id, model, effort }));
        onPickDone?.();
      } catch (e) {
        setError(String(e));
      } finally {
        setSending(false);
      }
      return;
    }
    if (!ready || (!queue && running)) return;
    const options: RunOptions =
      route === AUTO
        ? { mode: AUTO, effort: '', autoPolicy: policy, accessMode: session.accessMode, attachments }
        : { mode: account!.provider, accountId: account!.id, model, effort, accessMode: session.accessMode, attachments };
    if (continuation) {
      setSending(true);
      setError(null);
      try {
        await sync.call('continue_elsewhere', { id: session.id, message: continuation, options: { ...options, attachments: [] } });
        onContinuationDone?.();
      } catch (e) {
        setError(String(e));
      } finally {
        setSending(false);
      }
      return;
    }
    const routine = EVERY.exec(text.trim());
    if (queue && running && !routine) {
      const sent = text;
      const files = attachments;
      setQueueing(true);
      setError(null);
      try {
        await sync.call('queue_message', { id: session.id, text: sent, options });
        setText((value) => value === sent ? '' : value);
        setAttachments((value) => value.filter((file) => !files.includes(file)));
        sync.messageQueueChanged(session.id);
      } catch (e) {
        setError(String(e));
      } finally {
        setQueueing(false);
      }
      return;
    }
    if (running) return;
    if (routine) {
      if (!routine[1] || !routine[3]) return setError(t.routines.usage);
      setError(null);
      setSending(true);
      try {
        await sync.call('create_routine', { id: session.id, text: routine[3], every: routine[1], at: routine[2] ?? null, options: { ...options, attachments: [] } });
        setText('');
        setNotice(t.routines.created);
        sync.routinesChanged();
      } catch (e) {
        setError(String(e));
      } finally {
        setSending(false);
      }
      return;
    }
    setSending(true);
    setError(null);
    const sent = text;
    setText('');
    setAttachments([]);
    try {
      await sync.send(session.id, sent, options);
    } catch (e) {
      // The message stays in the transcript with its error; give the text back to edit.
      // Stopped before the turn started: nothing was recorded, so the text simply returns.
      // Anything typed meanwhile stays, after the returned text.
      setText((current) => (current.trim() ? `${sent}

${current}` : sent));
      setAttachments((current) => [...(options.attachments ?? []), ...current]);
      if (!isCancelled(e)) setError(String(e));
    } finally {
      setSending(false);
      input.current?.focus();
    }
  }

  const readBase64 = (file: File) =>
    new Promise<string>((resolve, reject) => {
      const reader = new FileReader();
      reader.onload = () => resolve(String(reader.result).split(',', 2)[1] ?? '');
      reader.onerror = () => reject(reader.error);
      reader.readAsDataURL(file);
    });

  // Picked or dropped files of any type: the daemon keeps a copy and the message carries its path.
  async function attach(files: File[]) {
    if (files.length === 0) return;
    setError(null);
    for (const file of files) {
      if (file.size > MAX_IMAGE) {
        setError(t.composer.fileTooLarge);
        continue;
      }
      try {
        const path = await sync.call<string>('save_attachment', { data: await readBase64(file), name: file.name });
        setAttachments((list) => [...list, path]);
      } catch (e) {
        setError(String(e));
      }
    }
  }

  const hasFiles = (e: DragEvent) => [...e.dataTransfer.types].includes('Files');

  function onKeyDown(e: KeyboardEvent<HTMLTextAreaElement>) {
    if (e.key === 'Enter' && (e.ctrlKey || e.metaKey) && !e.shiftKey && !e.nativeEvent.isComposing) {
      e.preventDefault();
      if (!e.repeat) void send(true);
      return;
    }
    if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing && commands.length === 1 && commands[0].prompt !== text) {
      e.preventDefault();
      return setText(commands[0].prompt);
    }
    if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing) {
      e.preventDefault();
      void send();
    }
  }

  async function onPaste(e: ClipboardEvent<HTMLTextAreaElement>) {
    const file = [...e.clipboardData.files].find((f) => f.type.startsWith('image/'));
    if (!file) return;
    e.preventDefault();
    if (file.size > MAX_IMAGE) return setError(t.composer.imageTooLarge);
    const data = await readBase64(file);
    sync.call<string>('save_pasted_image', { data, mime: file.type }).then(
      (path) => setAttachments((list) => [...list, path]),
      (err) => setError(String(err)),
    );
  }

  const routes = [...(pick ? [] : [{ id: AUTO, label: t.modeAuto }]), ...eligible.map((a) => ({ id: a.id, label: a.name }))];
  return (
    <form
      ref={form}
      className={s.composer}
      aria-label={t.composer.label}
      onSubmit={(e) => {
        e.preventDefault();
        void send();
      }}
    >
      {blocked && <p className={s.notice}>{t.banner.unconfirmed}</p>}
      {/* The service starts queued messages only after a turn that finished. */}
      {!running && session.status !== 'completed' && queued.some((item) => !item.starting && item.id !== taking) && <p className={s.notice}>{t.composer.queuePaused}</p>}
      {queued.some((item) => item.id !== taking) && <ul className={`${s.attachments} ${s.queue}`} aria-label={t.composer.queued}>
        {queued.filter((item) => item.id !== taking).map((item) => <li key={item.id}>
          <span>{visibleText(item.text)}</span>
          <button type="button" disabled={!!taking || running || item.starting || blocked || !connected} aria-label={t.composer.removeQueued} onClick={() => {
            // The service removes it from the queue; the text becomes an ordinary draft.
            setTaking(item.id);
            sync.call<{ text: string; attachments: string[] }>('take_queued_message', { id: session.id, message: item.id }).then((draft) => {
              setText((value) => value.trim() ? `${draft.text}\n\n${value}` : draft.text);
              setAttachments((value) => [...new Set([...draft.attachments, ...value])]);
              input.current?.focus();
            }, (e) => setError(String(e))).finally(() => {
              setTaking(undefined);
              sync.messageQueueChanged(session.id);
            });
          }}><Icon name="close" size={12} /></button>
        </li>)}
      </ul>}
      <div
        className={s.box}
        data-tour-target="composer"
        data-dragging={dragging ? '' : undefined}
        onDragOver={(e) => {
          if (!hasFiles(e)) return;
          e.preventDefault();
          setDragging(true);
        }}
        onDragLeave={(e) => {
          if (!e.currentTarget.contains(e.relatedTarget as Node | null)) setDragging(false);
        }}
        onDrop={(e) => {
          if (!hasFiles(e)) return;
          e.preventDefault();
          setDragging(false);
          void attach([...e.dataTransfer.files]);
        }}
      >
        <input
          ref={picker}
          type="file"
          multiple
          hidden
          tabIndex={-1}
          aria-hidden="true"
          onChange={(e) => {
            void attach([...(e.target.files ?? [])]);
            e.target.value = '';
          }}
        />
        {!choosing && attachments.length > 0 && (
          <ul className={s.attachments} aria-label={t.conversationText.attachments}>
            {attachments.map((a) => (
              <li key={a}>
                <span>{a.split(/[\\/]/).at(-1)?.replace(/^[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}-/, '')}</span>
                <button type="button" aria-label={t.composer.remove(a)} onClick={() => setAttachments((list) => list.filter((x) => x !== a))}>
                  <Icon name="close" size={12} />
                </button>
              </li>
            ))}
          </ul>
        )}
        {!choosing && commands.length > 0 && (
          <ul className={s.commands} aria-label={t.composer.commands}>
            {commands.map((c) => (
              <li key={c.name}>
                <button
                  type="button"
                  onClick={() => {
                    setText(c.prompt);
                    input.current?.focus();
                  }}
                >
                  <code>/{c.name}</code>
                  <span>{c.description}</span>
                </button>
              </li>
            ))}
          </ul>
        )}
        {choosing ? <p className={s.handoffHelp}>{pick ? t.autoChoice.pickHelp : t.recovery.elsewhereHelp}</p> : <textarea
          ref={input}
          className={s.input}
          rows={1}
          value={text}
          placeholder={t.composerPlaceholder}
          aria-label={t.composerPlaceholder}
          onChange={(e) => {
            setText(e.target.value);
            setNotice(null);
          }}
          onKeyDown={onKeyDown}
          onPaste={onPaste}
        />}
        <div className={s.toolbar}>
          <Select compact tourTarget="agent" label={t.composer.agent} value={route} options={routes} onChange={(id) => {
            if (id === route) return;
            setModels([]);
            setRoute(id);
          }} />
          {route === AUTO ? (
            <Select compact tourTarget="auto" label={t.composer.policy} value={policy} options={POLICIES.map((p) => ({ id: p, label: t.composer.policies[p] }))} onChange={setPolicy} />
          ) : (
            <>
              {models.length > 0 && model && <ModelSelect label={t.composer.model} value={model} options={models.map((m) => ({ id: m.id, label: m.id === 'default' && account?.provider === 'claude' ? t.composer.claudeDefault(m.resolvedId) : m.description === 'OpenCode · console credit' ? `${m.name} · ${t.composer.consoleCredit}` : m.description === 'OpenCode · free' ? `${m.name} · ${t.composer.free}` : m.name }))} onChange={(id) => {
                setModel(id);
                setEffort(models.find((m) => m.id === id)?.defaultEffort ?? '');
              }} />}
              {(account?.provider === 'gpt' || account?.provider === 'claude') && <IconButton icon="repeat" label={account.provider === 'claude' ? t.composer.refreshClaude : t.composer.refreshModels} isDisabled={!connected || loadingModels} onPress={() => {
                requested.current = true;
                setNotice(null);
                setError(null);
                setReload((n) => n + 1);
              }} />}
              {current && current.efforts.length > 0 && <Select compact label={t.composer.effort} value={current.efforts.includes(effort) ? effort : 'default'} options={[{ id: 'default', label: t.composer.effortDefault }, ...current.efforts.map((e) => ({ id: e, label: e }))]} onChange={(id) => setEffort(id === 'default' ? '' : id)} />}
            </>
          )}
          {choosing ? <Button variant="plain" onPress={pick ? onPickDone : onContinuationDone}>{t.cancel}</Button> : <>
          <Select
            compact
            tourTarget="access"
            label={t.composer.access}
            value={session.accessMode}
            options={ACCESS.map((a) => ({ id: a, label: t.access[a] }))}
            onChange={(mode) => sync.call('set_session_access_mode', { id: session.id, mode }).then(() => sync.resync(), (e) => setError(String(e)))}
          />
          <IconButton icon="paperclip" label={t.composer.attach} isDisabled={!connected} onPress={() => {
            input.current?.focus();
            picker.current?.click();
          }} />
          </>}
          <span className={s.spacer} />
          {!choosing && tokens !== null && <span className={s.tokens}>{t.composer.tokens(formatNumber(locale, tokens))}</span>}
          {running && !pick ? (
            <Button variant="secondary" data-tour-target="stop" onPress={() => sync.call('cancel_run', { id: session.id }).catch((e) => setError(String(e)))}>
              {t.stop}
            </Button>
          ) : (
            <Button variant="primary" type="submit" isDisabled={!canSend}>
              {pick ? t.autoChoice.run : continuation ? t.recovery.continueTask : t.send}
            </Button>
          )}
        </div>
      </div>
      {importing && <IssueImport onClose={() => onImportDone?.()} onAttach={async (files, references) => {
        const paths: string[] = [];
        for (const file of files) paths.push(await sync.call<string>('save_attachment', { data: await readBase64(file), name: file.name }));
        setAttachments((current) => [...paths, ...current]);
        setText((current) => [current.trimEnd(), references.length === 1 ? t.issue.draft(references[0]) : t.issue.draftMany(references.join(', '))].filter(Boolean).join('\n\n'));
        requestAnimationFrame(() => input.current?.focus());
      }} />}
      {notice && (
        <p className={s.hint} role="status">
          {notice}
        </p>
      )}
      {(error || queueState?.error) && (
        <p className={s.error} role="alert">
          {daemonText(t, error || queueState?.error || '')}
        </p>
      )}
    </form>
  );
}
