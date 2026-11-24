import Routines from './components/Routines';
import Select from './components/Select';
import { lazy, Suspense, useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type { ClipboardEvent } from 'react';
import { useReducedMotion } from 'framer-motion';
import { Check, Download, Folder, Plus, Search, X, Circle, Shrink, ArrowRight } from 'lucide-react';
import ImportSessions from './components/ImportSessions';
import ProviderOptions from './components/ProviderOptions';
import { saveSettings, useAppSettings } from './lib/settings';
import type { SettingsTab } from './settings/SettingsPanel';
import { visibleInterval } from './lib/visible';
import { useCaptureHotkey } from './lib/useCaptureHotkey';
import {
  applyEvent,
  mergeMessages,
  approvalSnapshot,
  call,
  decideApproval,
  desktop,
  onApprovalChange,
  onUsage,
  onServiceChange,
  subscribe,
  type ApprovalSnapshot,
} from './lib/bridge';
import { localAssistant } from './features/local-assistant/instance';
import { nameNewChat } from './features/local-assistant/autoTitle';
import { Draft } from './features/local-assistant/draft';
import DraftSheet from './components/DraftSheet';
import Transcript from './components/Transcript';
import { useLatestCallback } from './lib/useLatestCallback';
import ExecutionSummary from './components/ExecutionSummary';
import { AttachmentList, ErrorBanner } from './components/ComposerParts';
import { ProjectList, SessionList } from './components/Sidebar';
import { active, mergeUsage, providerOf } from './lib/messages';
import Welcome from './components/Welcome';
import GuidedTour, { TOUR_KEY } from './components/GuidedTour';
import Topbar from './components/Topbar';
import { ComposerToolbar, TokenCaption } from './components/Composer';
import UsagePopover from './components/UsagePopover';
import ContextMeter from './components/ContextMeter';
import CommandPalette from './components/CommandPalette';
import { runCommand, type Command } from './lib/commands';
import { appCommands, conversationCommands } from './lib/appCommands';
import {
  contextWindow,
  estimateTokens,
  lastMeasurement,
  contextUse as measureContext,
} from './lib/context';
import type {
  Account,
  AccessMode,
  Workspace,
  Message,
  Mode,
  Plan,
  AccountUsage,
  RewindPreview,
  RunEvent,
  Session,
  Status,
} from './lib/types';
import { errorText, Mark, nameOf } from './lib/util';
import { useI18n } from './lib/i18n';
import { draftKey, useConversationDrafts, type ComposerDraft } from './lib/useConversationDrafts';
import { inboxShows } from './features/gatekeeper/contracts';
import { INSERT_PROMPT, PLUGINS_CHANGED, THEME_KEY, themeCss } from './lib/plugins';
import { usePluginContributions } from './lib/usePlugins';

// Loaded on first use, so starting Lumen parses less code.
const SettingsPanel = lazy(() => import('./settings/SettingsPanel'));
const GatekeeperPanel = lazy(() => import('./features/gatekeeper/GatekeeperPanel'));
const ProjectInspector = lazy(() => import('./components/ProjectInspector'));
const tokens = estimateTokens;
interface Submission {
  sessionId: string | null;
  anchor?: string;
  message: Message;
  draft: ComposerDraft;
  failure?: string;
}

export default function App() {
  const [routineVersion, setRoutineVersion] = useState(0);
  const { t } = useI18n();
  const [sessions, setSessions] = useState<Session[]>([]);
  const [accounts, setAccounts] = useState<Account[]>([]);
  const [sessionsReady, setSessionsReady] = useState(false);
  const [accountsReady, setAccountsReady] = useState(false);
  const [tourSeen, setTourSeen] = useState(() => !!localStorage.getItem(TOUR_KEY));
  const [tourStep, setTourStep] = useState<number | null>(null);
  const tourReturn = useRef<{ sidebar: boolean; opener: HTMLElement | null }>({
    sidebar: false,
    opener: null,
  });
  useEffect(() => {
    if (sessionsReady && accountsReady && !tourSeen && (sessions.length || accounts.length)) {
      setTourSeen(true);
      try {
        localStorage.setItem(TOUR_KEY, 'returning-user');
      } catch {
        /* Local dismissal still applies. */
      }
    }
  }, [sessionsReady, accountsReady, tourSeen, sessions.length, accounts.length]);
  const [selected, setSelected] = useState<string | null>(null);
  const [messages, setMessages] = useState<Message[]>([]);
  const streamRevision = useRef(0);
  const [search, setSearch] = useState('');
  const [offset, setOffset] = useState(0);
  const [hasMore, setHasMore] = useState(false);
  const composer = useConversationDrafts(selected);
  const {
    text: draft,
    setText: setDraft,
    attachments: attached,
    setAttachments: setAttached,
  } = composer;
  const sending = useRef(false);
  const [submissions, setSubmissions] = useState<Record<string, Submission>>({});
  const [slashDismissed, setSlashDismissed] = useState(false);
  const [slashIndex, setSlashIndex] = useState(0);
  const [autoPolicy, setAutoPolicy] = useState(
    () => localStorage.getItem('lumen-auto-policy') || 'default',
  );
  const [balanceUsage, setBalanceUsage] = useState(
    () => localStorage.getItem('lumen-balance-usage') === 'true',
  );
  const [projectForm, setProjectForm] = useState(false);
  const [importing, setImporting] = useState(false);
  const [projectName, setProjectName] = useState('');
  const [projectFilter, setProjectFilter] = useState('*');
  const [context, setContext] = useState<{ session: Session; x: number; y: number } | null>(null);
  const contextTrigger = useRef<HTMLElement | null>(null);
  const [renameTarget, setRenameTarget] = useState<Session | null>(null);
  const [renamePos, setRenamePos] = useState({ x: 0, y: 0 });
  const [usagePos, setUsagePos] = useState({ left: 276, bottom: 74 });
  const [deleteTarget, setDeleteTarget] = useState<Session | null>(null);
  const [agyNotice, setAgyNotice] = useState(false);
  const [agyHide, setAgyHide] = useState(false);
  const [mode, setMode] = useState<Mode>(() => {
    const saved = localStorage.getItem('lumen-provider-mode');
    return [
      'claude',
      'gpt',
      'antigravity',
      'ollama',
      'opencode',
      'cursor',
      'openaiapi',
      'anthropicapi',
      'googleapi',
      'auto',
      'both',
    ].includes(saved || '')
      ? (saved as Mode)
      : 'auto';
  });
  const [accountId, setAccountId] = useState('');
  const [model, setModel] = useState('');
  const [effort, setEffort] = useState('');
  const [accessMode, setAccessMode] = useState<AccessMode>('read-only');
  const [catalogReady, setCatalogReady] = useState(false);
  const [workspaces, setWorkspaces] = useState<Workspace[]>([]);
  const [workspaceId, setWorkspaceId] = useState(
    () => localStorage.getItem('lumen-workspace-id') || '',
  );
  const [folderBusy, setFolderBusy] = useState(false);
  const [advanced, setAdvanced] = useState(false);
  const [settings, setSettings] = useState(false);
  const [inspector, setInspector] = useState(false);
  // The settings code loads the first time the panel opens, then stays mounted for its exit animation.
  const [settingsUsed, setSettingsUsed] = useState(false);
  if (settings && !settingsUsed) setSettingsUsed(true);
  const [settingsTab, setSettingsTab] = useState<SettingsTab>('general');
  const openSettings = (tab: SettingsTab = 'general') => {
    if (tourStep !== null) closeTour(false, false);
    if (document.activeElement?.closest('#conversation-sidebar')) sidebarToggle.current?.focus();
    setSidebar(false);
    setContext(null);
    setUsageOpen(false);
    settingsOpener.current = document.activeElement as HTMLElement | null;
    setSettingsTab(tab);
    setSettings(true);
  };
  const [sidebar, setSidebar] = useState(() => window.matchMedia('(min-width: 801px)').matches);
  const sidebarToggle = useRef<HTMLButtonElement>(null);
  const [logoPulse, setLogoPulse] = useState(0);
  const closeSidebar = useCallback(() => {
    if (document.activeElement?.closest('#conversation-sidebar, .sidebar-scrim'))
      sidebarToggle.current?.focus();
    setSidebar(false);
  }, []);
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const [renaming, setRenaming] = useState(false);
  const [renameValue, setRenameValue] = useState('');
  const [plan, setPlan] = useState<Plan | null>(null);
  const [usage, setUsage] = useState<AccountUsage[]>([]);
  const [usageClock, setUsageClock] = useState(Date.now());
  const usageRequests = useRef(new Map<string, Promise<void>>());
  useEffect(() => {
    return visibleInterval(() => setUsageClock(Date.now()), 15_000);
  }, []);
  useEffect(() => {
    const now = Date.now();
    const nextReset = Math.min(
      ...usage
        .flatMap((row) => row.windows.map((w) => w.resetsAt))
        .filter((time) => Number.isFinite(time) && time > now),
    );
    if (!Number.isFinite(nextReset)) return;
    // Browser timers cannot represent delays beyond approximately 24 days.
    const timer = window.setTimeout(
      () => setUsageClock(Date.now()),
      Math.min(nextReset - now + 1, 2_147_483_647),
    );
    return () => window.clearTimeout(timer);
  }, [usage, usageClock]);
  useEffect(() => {
    let disposed = false;
    let unsubscribe: (() => void) | undefined;
    void onUsage((row) => {
      setUsage((old) => mergeUsage(old, [row]));
    }).then((stop) => {
      if (disposed) stop();
      else unsubscribe = stop;
    });
    return () => {
      disposed = true;
      unsubscribe?.();
    };
  }, []);
  const [usageOpen, setUsageOpen] = useState(false);
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [theme, setTheme] = useState(() => localStorage.getItem('lumen-theme') || 'system');
  const [workspace, setWorkspace] = useState(() => localStorage.getItem('lumen-workspace') || '');
  const [sheet, setSheet] = useState<{ kind: 'commit' | 'handoff'; draft: Draft } | null>(null);
  const [autoReview] = useState(() => localStorage.getItem('lumen-auto-review') === 'true');
  const appSettings = useAppSettings();
  useEffect(() => {
    if (appSettings) localAssistant.configure(appSettings.localAssistant);
  }, [appSettings]);
  const [rewindTarget, setRewindTarget] = useState<{ id: string; preview: RewindPreview } | null>(
    null,
  );
  const [, setTick] = useState(0);
  const selectedRef = useRef(selected);
  selectedRef.current = selected;
  const bottom = useRef<HTMLDivElement>(null);
  const input = useRef<HTMLTextAreaElement>(null);
  const searchInput = useRef<HTMLInputElement>(null);
  const reduced = useReducedMotion();
  // Filtering the sidebar must not discard the active conversation's workspace or run state.
  const activeSession = useRef<Session | undefined>(undefined);
  const session =
    sessions.find((s) => s.id === selected) ||
    (activeSession.current?.id === selected ? activeSession.current : undefined);
  if (session) activeSession.current = session;
  const running = active(session?.status) || busy;
  const plugins = usePluginContributions();
  const [pluginTheme, setPluginTheme] = useState(() => localStorage.getItem(THEME_KEY) || '');
  useEffect(() => {
    const sync = () => setPluginTheme(localStorage.getItem(THEME_KEY) || '');
    window.addEventListener(PLUGINS_CHANGED, sync);
    return () => window.removeEventListener(PLUGINS_CHANGED, sync);
  }, []);
  const slashMatch = /^\/([a-z0-9-]*)$/i.exec(draft);
  const slashCommands: { name: string; description: string; prompt?: string }[] = [
    { name: 'workspace', description: t('Change the conversation folder') },
    { name: 'compact', description: t('Continue in a fresh session with a summary') },
    ...plugins.slashCommands,
  ].filter((command) => command.name.startsWith(slashMatch?.[1].toLowerCase() ?? ''));
  const showSlash = !!slashMatch && !slashDismissed && slashCommands.length > 0;
  // The backend sizes the prompt the next turn would send. It refreshes when a run ends, the
  // chat changes or its permission mode changes; until then the meter uses visible text.
  const [promptEstimate, setPromptEstimate] = useState<{ id: string; tokens: number } | null>(null);
  const [draftEstimate, setDraftEstimate] = useState<{ text: string; tokens: number } | null>(null);
  useEffect(() => {
    let active = true;
    const timer = setTimeout(() => {
      void call<number>('count_tokens', { text: draft })
        .then((count) => {
          if (active) setDraftEstimate({ text: draft, tokens: count });
        })
        .catch(() => {});
    }, 150);
    return () => {
      active = false;
      clearTimeout(timer);
    };
  }, [draft]);
  const sessionId = session?.id;
  const sessionAccess = session?.accessMode;
  useEffect(() => {
    if (!sessionId || running) return;
    let gone = false;
    void call<number>('prompt_estimate', { id: sessionId })
      .then((tokens) => {
        if (!gone) setPromptEstimate({ id: sessionId, tokens });
      })
      .catch(() => {
        if (!gone) setPromptEstimate(null);
      });
    return () => {
      gone = true;
    };
  }, [sessionId, sessionAccess, running]);
  const currentWorkspace = session?.workspace || workspace;
  const attachCapture = useCallback(
    (path: string) => setAttached((previous) => [...new Set([...previous, path])]),
    [selected],
  );
  useCaptureHotkey(currentWorkspace, attachCapture, setError);
  const currentWorkspaceId = session ? session.workspaceId || '' : workspaceId;
  const namedWorkspace = workspaces.find((w) => w.id === currentWorkspaceId);
  useEffect(() => {
    void call<Workspace[]>('list_workspaces')
      .then(setWorkspaces)
      .catch((e) => setError(errorText(e)));
  }, []);
  // Settings behaves like a modal for the keyboard: focus moves in, stays in, and returns.
  const settingsOpener = useRef<HTMLElement | null>(null);
  useEffect(() => {
    if (!settings) {
      const opener = settingsOpener.current;
      if (opener) {
        if (opener.isConnected && !opener.closest('[inert]') && opener !== document.body)
          opener.focus();
        else sidebarToggle.current?.focus();
      }
      return;
    }
    // The panel moves focus in itself once its code has loaded.
    const background = [
      ...document.querySelectorAll<HTMLElement>('.workspace, .sidebar, .sidebar-toggle'),
    ];
    const previous = background.map((element) => ({
      inert: element.inert,
      hidden: element.getAttribute('aria-hidden'),
    }));
    background.forEach((element) => {
      element.inert = true;
      element.setAttribute('aria-hidden', 'true');
    });
    return () =>
      background.forEach((element, index) => {
        element.inert = previous[index].inert;
        if (previous[index].hidden === null) element.removeAttribute('aria-hidden');
        else element.setAttribute('aria-hidden', previous[index].hidden!);
      });
  }, [settings]);

  const refresh = useCallback(async () => {
    // Every page, so each project group shows all of its conversations.
    let list: Session[] = [];
    for (;;) {
      const page = await call<Session[]>('list_sessions', { search, offset: list.length });
      list = [...list, ...page];
      if (page.length < 100) break;
    }
    setSessions(list);
    setSessionsReady(true);
    setOffset(Math.max(0, list.length - 100));
    setHasMore(false);
  }, [search]);
  const refreshRef = useRef(refresh);
  refreshRef.current = refresh;
  const loadAccounts = useCallback(async () => {
    setAccounts(await call<Account[]>('list_accounts'));
    setAccountsReady(true);
  }, []);
  useEffect(() => {
    localStorage.setItem('lumen-provider-mode', mode);
  }, [mode]);
  useEffect(() => {
    if (!accountsReady || mode === 'auto') return;
    const available =
      mode === 'both'
        ? accounts.some((a) => a.provider === 'claude') &&
          accounts.some((a) => a.provider === 'gpt')
        : accounts.some((a) => a.provider === mode);
    if (!available) setMode('auto');
  }, [accounts, accountsReady, mode]);
  const loadUsage = useCallback(async () => {
    const saved = await call<AccountUsage[]>('get_usage');
    setUsage((old) => mergeUsage(old, saved));
    await Promise.all(
      accounts
        .filter((a) => ['gpt', 'antigravity'].includes(a.provider))
        .map((a) => {
          const pending = usageRequests.current.get(a.id);
          if (pending) return pending;
          const request = (async () => {
            try {
              const row = await call<AccountUsage>('refresh_usage', { id: a.id });
              setUsage((old) => mergeUsage(old, [row]));
            } catch {
              // Keep the last snapshot; reopening Usage retries the query.
            }
          })().finally(() => usageRequests.current.delete(a.id));
          usageRequests.current.set(a.id, request);
          return request;
        }),
    );
  }, [accounts]);
  useEffect(() => {
    void loadUsage().catch(() => {});
  }, [loadUsage]);
  useEffect(() => {
    if (usageOpen) void loadUsage().catch(() => {});
  }, [usageOpen, loadUsage]);
  useEffect(() => {
    void refresh().catch((e) => setError(errorText(e)));
  }, [refresh]);
  useEffect(() => {
    let gone = false;
    let dispose = () => {};
    void onServiceChange((state, message) => {
      if (state !== 'resync') {
        setError(
          message ||
            'Connection to the local service was lost. Reopen Lumen to reconnect; interrupted work requires Resume.',
        );
        return;
      }
      void refreshRef.current().catch((e) => setError(errorText(e)));
      const id = selectedRef.current;
      if (id)
        void call<Message[]>('get_messages', { id })
          .then((snapshot) => {
            if (selectedRef.current === id)
              setMessages((current) => mergeMessages(snapshot, current));
          })
          .catch((e) => setError(errorText(e)));
    }).then((off) => {
      if (gone) off();
      else dispose = off;
    });
    return () => {
      gone = true;
      dispose();
    };
  }, []);
  useEffect(() => visibleInterval(() => setTick((n) => n + 1), 15_000), []);
  useEffect(() => {
    void loadAccounts().catch((e) => setError(errorText(e)));
  }, [loadAccounts]);
  useEffect(() => {
    let gone = false;
    setMessages([]);
    setPlan(null);
    setRenaming(false);
    if (selected)
      void call<Message[]>('get_messages', { id: selected })
        .then((m) => {
          if (!gone) setMessages((current) => mergeMessages(m, current));
        })
        .catch((e) => {
          if (!gone) setError(errorText(e));
        });
    return () => {
      gone = true;
    };
  }, [selected]);
  useEffect(() => {
    if (session?.accessMode) setAccessMode(session.accessMode);
  }, [selected, session?.accessMode]);
  useEffect(() => {
    const media = matchMedia('(prefers-color-scheme: dark)');
    const apply = () => {
      document.documentElement.dataset.theme =
        theme === 'system' ? (media.matches ? 'dark' : 'light') : theme;
    };
    apply();
    media.addEventListener('change', apply);
    localStorage.setItem('lumen-theme', theme);
    return () => media.removeEventListener('change', apply);
  }, [theme]);
  useEffect(() => {
    let gone = false;
    let dispose = () => {};
    // Streamed tokens arrive many times per frame. Apply them once per animation frame, so the
    // transcript (and its markdown) renders at most once per frame instead of once per token.
    let queued: RunEvent[] = [];
    let frame = 0;
    const flush = () => {
      frame = 0;
      const batch = queued.filter((e) => e.sessionId === selectedRef.current);
      queued = [];
      if (batch.length) setMessages((m) => batch.reduce(applyEvent, m));
    };
    void subscribe((event: RunEvent) => {
      if (event.sessionId === selectedRef.current) streamRevision.current++;
      if (event.kind === 'workspace') {
        const updated = JSON.parse(event.text) as Session;
        if (activeSession.current?.id === updated.id) activeSession.current = updated;
        setSessions((list) => list.map((s) => (s.id === updated.id ? updated : s)));
        return;
      }
      queued.push(event);
      if (event.kind === 'delta' || event.kind === 'thinking' || event.kind === 'orchestra-delta') {
        if (!frame) frame = requestAnimationFrame(flush);
      } else {
        if (frame) cancelAnimationFrame(frame);
        flush();
      }
      if (event.kind === 'start' || event.kind === 'status' || event.kind === 'done') {
        const status = event.kind === 'start' ? 'waiting' : (event.text as Status);
        if (activeSession.current?.id === event.sessionId)
          activeSession.current = { ...activeSession.current, status };
        setSessions((list) => list.map((s) => (s.id === event.sessionId ? { ...s, status } : s)));
      }
      if (event.kind === 'done') {
        if (event.sessionId === selectedRef.current)
          void call<Message[]>('get_messages', { id: event.sessionId })
            .then((m) => {
              if (event.sessionId === selectedRef.current)
                setMessages((current) => mergeMessages(m, current));
            })
            .catch((e) => setError(errorText(e)));
        void refreshRef.current().catch((e) => setError(errorText(e)));
        const chat = activeSession.current;
        if (chat?.id === event.sessionId)
          void call<Message[]>('get_messages', { id: chat.id })
            .then((m) => nameNewChat(localAssistant, chat, m, () => activeSession.current?.title))
            .then((title) => {
              if (!title) return;
              if (activeSession.current?.id === chat.id)
                activeSession.current = { ...activeSession.current, title };
              return refreshRef.current();
            })
            .catch(() => {
              // The helper is optional: a failed title keeps the derived one.
            });
      }
    }).then((fn) => {
      if (gone) fn();
      else dispose = fn;
    });
    return () => {
      gone = true;
      if (frame) cancelAnimationFrame(frame);
      dispose();
    };
  }, []);
  useEffect(() => {
    // While a reply streams, follow it without animation: a smooth scroll restarted every frame
    // stutters and keeps the compositor busy.
    // Keep a connector's explanation visible while its form awaits explicit consent.
    if (running && document.querySelector('.connector-request[data-pending="true"]')) return;
    bottom.current?.scrollIntoView({
      behavior: reduced || running ? 'instant' : 'smooth',
      block: 'end',
    });
  }, [messages, reduced, running]);
  // Shortcuts run registry commands through this ref, so the window listener sees current state.
  const commandsRef = useRef<Command[]>([]);
  useEffect(() => {
    const fn = (e: KeyboardEvent) => {
      if (tourStep !== null) {
        if (e.key === 'Escape') closeTour(false);
        return;
      }
      if (settings && e.key !== 'Escape' && e.key !== 'Tab') return;
      if ((e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        setPaletteOpen((open) => !open);
        return;
      }
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'p') {
        e.preventDefault();
        runCommand(commandsRef.current, 'new-project');
        return;
      }
      if (settings) {
        if (e.key === 'Escape') setSettings(false);
        if (e.key === 'Tab') {
          const items = [
            ...document.querySelectorAll<HTMLElement>(
              '.settings-panel button:not(:disabled), .settings-panel input:not(:disabled), .settings-panel select:not(:disabled), .settings-panel textarea, .settings-panel summary',
            ),
          ].filter((el) => el.offsetParent !== null);
          const first = items[0];
          const last = items.at(-1);
          if (e.shiftKey && document.activeElement === first) {
            e.preventDefault();
            last?.focus();
          } else if (!e.shiftKey && document.activeElement === last) {
            e.preventDefault();
            first?.focus();
          }
        }
        return;
      }
      if ((e.ctrlKey || e.metaKey) && e.key === 'n') {
        e.preventDefault();
        runCommand(commandsRef.current, 'new-chat');
      }
      if (
        e.key === '/' &&
        !(
          e.target instanceof HTMLElement &&
          (['INPUT', 'TEXTAREA', 'SELECT'].includes(e.target.tagName) || e.target.isContentEditable)
        )
      ) {
        e.preventDefault();
        runCommand(commandsRef.current, 'search');
      }
      if (e.key === 'Escape') {
        if (context) {
          setContext(null);
          return;
        }
        if (projectForm) {
          setProjectForm(false);
          return;
        }
        closeSidebar();
      }
    };
    window.addEventListener('keydown', fn);
    return () => window.removeEventListener('keydown', fn);
  }, [settings, closeSidebar, context, projectForm, tourStep]);

  async function pickFolder() {
    if (!desktop) return 'Browser preview';
    const { open } = await import('@tauri-apps/plugin-dialog');
    const path = await open({
      directory: true,
      multiple: false,
      title: 'Choose conversation folder',
      defaultPath: currentWorkspace || undefined,
    });
    return typeof path === 'string' ? path : null;
  }
  async function bindFolder(folder: string, wid: string) {
    if (session) {
      const updated = await call<Session>('set_session_workspace', {
        id: session.id,
        workspaceId: wid || null,
        folder,
      });
      activeSession.current = updated;
      setSessions((list) => list.map((s) => (s.id === updated.id ? updated : s)));
    }
    setWorkspace(folder);
    setWorkspaceId(wid);
    localStorage.setItem('lumen-workspace', folder);
    localStorage.setItem('lumen-workspace-id', wid);
  }
  async function chooseFolder() {
    setFolderBusy(true);
    try {
      const folder = await pickFolder();
      if (folder) await bindFolder(folder, currentWorkspaceId);
      return folder;
    } finally {
      setFolderBusy(false);
    }
  }
  async function attachFiles() {
    if (!desktop) return;
    try {
      const { open } = await import('@tauri-apps/plugin-dialog');
      const paths = await open({ multiple: true, directory: false, title: 'Attach files' });
      if (Array.isArray(paths))
        setAttached((current) => [...new Set([...current, ...paths])].slice(0, 50));
      else if (typeof paths === 'string')
        setAttached((current) => [...new Set([...current, paths])].slice(0, 50));
    } catch (e) {
      setError(errorText(e));
    }
  }
  async function pasteImage(e: ClipboardEvent<HTMLTextAreaElement>) {
    const item = Array.from(e.clipboardData.items).find((entry) => entry.type.startsWith('image/'));
    const file = item?.getAsFile();
    if (!file) return;
    e.preventDefault();
    if (!desktop) {
      setError('Paste images in the Lumen desktop app.');
      return;
    }
    try {
      const bytes = new Uint8Array(await file.arrayBuffer());
      let binary = '';
      for (let offset = 0; offset < bytes.length; offset += 0x8000)
        binary += String.fromCharCode(...bytes.subarray(offset, offset + 0x8000));
      const path = await call<string>('save_pasted_image', {
        data: btoa(binary),
        mime: file.type || 'image/png',
      });
      setAttached((current) => [...new Set([...current, path])].slice(0, 50));
    } catch (error) {
      setError(errorText(error));
    }
  }
  async function chooseWorkspace(id: string) {
    setFolderBusy(true);
    try {
      if (session) await moveSession(session, id);
      else {
        setWorkspaceId(id);
        localStorage.setItem('lumen-workspace-id', id);
      }
    } catch (e) {
      setError(errorText(e));
    } finally {
      setFolderBusy(false);
    }
  }
  async function createProject() {
    try {
      const project = await call<Workspace>('add_workspace', {
        name: projectName.trim(),
        folder: '',
      });
      setWorkspaces(await call<Workspace[]>('list_workspaces'));
      setWorkspaceId(project.id);
      localStorage.setItem('lumen-workspace-id', project.id);
      setProjectFilter(project.id);
      setSelected(null);
      setProjectName('');
      setProjectForm(false);
    } catch (e) {
      setError(errorText(e));
    }
  }
  async function moveSession(s: Session, id: string) {
    try {
      const updated = await call<Session>('set_session_workspace', {
        id: s.id,
        workspaceId: id || null,
        folder: s.workspace,
      });
      if (activeSession.current?.id === s.id) activeSession.current = updated;
      await refresh();
      setContext(null);
    } catch (e) {
      setError(errorText(e));
    }
  }
  /** Options shared by a new turn and by Orchestra's follow-up steps. */
  function runOptions(override?: { mode: Mode; auditOf: string }) {
    const manual = !override && mode !== 'auto' && mode !== 'both';
    return {
      mode: override?.mode ?? mode,
      accountId: manual && accountId ? accountId : null,
      model: manual ? model || null : null,
      effort: manual ? effort : '',
      accessMode: override ? 'read-only' : accessMode,
      autoPolicy,
      balanceUsage,
      autoReview: override ? false : autoReview,
      attachments: override ? [] : attached,
      auditOf: override?.auditOf ?? null,
    };
  }
  async function orchestra(command: string, args: Record<string, unknown>) {
    if (!session) return;
    setBusy(true);
    setError('');
    try {
      await call(command, { id: session.id, options: { ...runOptions(), mode: 'auto' }, ...args });
      setMessages(await call<Message[]>('get_messages', { id: session.id }));
      await refresh();
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  }
  function forgetSubmission(id: string) {
    setSubmissions((all) => {
      const next = { ...all };
      delete next[id];
      return next;
    });
  }

  async function checkSubmission(id: string, submission: Submission, failure = submission.failure) {
    if (!submission.sessionId) return;
    try {
      const snapshot = await call<Message[]>('get_messages', { id: submission.sessionId });
      const accepted = snapshot.some((message) => message.id === id);
      if (!accepted && !failure) throw new Error(t('Delivery not confirmed'));
      if (selectedRef.current === submission.sessionId) setMessages(snapshot);
      if (failure) {
        composer.fail(
          draftKey(submission.sessionId),
          accepted ? failure : `${failure} ${t('Draft restored in this conversation.')}`,
          accepted ? undefined : submission.draft,
        );
      }
      forgetSubmission(id);
    } catch {
      // The command may have been accepted. Keep the original payload visible; never resend it.
      setSubmissions((all) => ({
        ...all,
        [id]: { ...submission, failure, message: { ...submission.message, delivery: 'uncertain' } },
      }));
    }
  }
  async function send(
    override?: { text: string; mode: Mode; auditOf: string },
    commandText?: string,
  ) {
    const text = override?.text ?? commandText ?? draft.trim();
    const runMode = override?.mode ?? mode;
    if (
      !text ||
      folderBusy ||
      sending.current ||
      Object.values(submissions).some((s) => s.sessionId === selected)
    )
      return;
    if (running) {
      if (!override && /^\/(compact|workspace)(?:\s|$)/i.test(text))
        setError(t('Wait for the current response to finish before using this command.'));
      return;
    }
    const routine =
      !override &&
      /^\/every(?:\s+(\S+))?(?:\s+(\d{1,2}:\d{2})(?=\s))?(?:\s+([\s\S]+))?$/i.exec(text);
    if (routine) {
      if (!session) {
        setError(t('Start the conversation first, then add a recurring task to it.'));
        return;
      }
      if (!routine[1] || !routine[3]) {
        setError(
          t(
            'Use /every <interval> <task>, for example /every 1d check for outdated dependencies or /every monday 09:00 summarize open TODOs.',
          ),
        );
        return;
      }
      try {
        await call('create_routine', {
          id: session.id,
          text: routine[3],
          every: routine[1],
          at: routine[2],
          options: { ...runOptions(), mode, attachments: [] },
        });
        composer.clearTextIfUnchanged(composer.key, draft);
        setRoutineVersion((v) => v + 1);
        setError('');
      } catch (e) {
        setError(errorText(e));
      }
      return;
    }
    if (!override && text.toLowerCase() === '/workspace') {
      setError(t('Enter an absolute path after /workspace.'));
      return;
    }
    if (!override && text.toLowerCase() === '/compact') {
      if (!session || !messages.length) {
        setError(t('Open a conversation with messages before compacting.'));
        return;
      }
      setBusy(true);
      setError('');
      try {
        if (await compact()) {
          if (!commandText) composer.clearTextIfUnchanged(composer.key, draft);
        }
      } finally {
        setBusy(false);
        if (selectedRef.current === selected) input.current?.focus();
      }
      return;
    }
    if (desktop && !override && mode !== 'auto' && mode !== 'both' && !catalogReady) {
      setError('Load the official model catalog before sending.');
      return;
    }
    setError('');
    if (!desktop) {
      setError(
        'This is a browser preview. Run the desktop app to connect your accounts and start a conversation.',
      );
      return;
    }
    if (!accounts.length) {
      openSettings('accounts');
      return;
    }
    sending.current = true;
    setBusy(true);
    let submission: Submission | undefined;
    const clientMessageId = crypto.randomUUID();
    let accepted = false;
    try {
      let s = session;
      // A folder picker can be cancelled. Only clear the draft once a destination is known.
      const folder = s?.workspace || workspace || (await chooseFolder());
      if (!folder) return;
      submission = {
        sessionId: s?.id ?? null,
        anchor: messages.at(-1)?.id,
        message: {
          id: clientMessageId,
          role: 'user',
          text,
          activity:
            override || !attached.length
              ? []
              : [{ kind: 'attachments', text: attached.join('\n') }],
          delivery: 'sending',
          submittedAt: Date.now(),
        },
        draft: {
          text: override ? '' : draft,
          attachments: override ? [] : [...attached],
          error: '',
        },
      };
      setSubmissions((all) => ({ ...all, [clientMessageId]: submission! }));
      if (!override) composer.clear(composer.key);
      if (!s) {
        s = await call<Session>('create_session', { workspace: folder });
        submission = { ...submission, sessionId: s.id };
        setSubmissions((all) => ({ ...all, [clientMessageId]: submission! }));
        setSessions((list) => [s!, ...list]);
        if (selectedRef.current === selected) {
          composer.move(composer.key, draftKey(s.id));
          setSelected(s.id);
        }
        if (workspaceId)
          s = await call<Session>('set_session_workspace', { id: s.id, workspaceId, folder });
      }
      const result = await call<Plan>('send_message', {
        id: s.id,
        text,
        clientMessageId,
        options: { ...runOptions(override), mode: runMode, attachments: override ? [] : attached },
      });
      accepted = true;
      if (selectedRef.current === s.id) setPlan(result);
      await checkSubmission(clientMessageId, submission);
      await refresh();
    } catch (e) {
      const failure = errorText(e);
      if (submission?.sessionId) {
        if (accepted) composer.fail(draftKey(submission.sessionId), failure);
        else await checkSubmission(clientMessageId, submission, failure);
      } else {
        forgetSubmission(clientMessageId);
        if (submission && !override) composer.fail(composer.key, failure, submission.draft);
        else if (selectedRef.current === selected) setError(failure);
      }
    } finally {
      sending.current = false;
      setBusy(false);
      if (selectedRef.current === (submission?.sessionId ?? selected)) input.current?.focus();
    }
  }
  async function update(s: Session, title = s.title, pinned = s.pinned) {
    try {
      await call('update_session', { id: s.id, title, pinned });
      if (activeSession.current?.id === s.id) activeSession.current = { ...s, title, pinned };
      await refresh();
      setRenaming(false);
    } catch (e) {
      setError(errorText(e));
    }
  }
  async function changeAccessMode(next: AccessMode) {
    setAccessMode(next);
    if (
      next === 'file-edits' &&
      accounts.some((a) => a.provider === 'antigravity') &&
      localStorage.getItem('lumen-agy-file-edits-notice') !== 'hidden'
    )
      setAgyNotice(true);
    if (next !== 'read-only' && mode === 'both') setMode('auto');
    if (!session) return;
    try {
      const updated = await call<Session>('set_session_access_mode', {
        id: session.id,
        mode: next,
      });
      activeSession.current = updated;
      setSessions((list) => list.map((item) => (item.id === updated.id ? updated : item)));
    } catch (e) {
      setError(errorText(e));
    }
  }
  async function remove(s: Session) {
    if (Object.values(submissions).some((submission) => submission.sessionId === s.id)) {
      setError(t('Wait for message delivery before deleting this conversation.'));
      return;
    }
    try {
      await call('delete_session', { id: s.id });
      composer.remove(draftKey(s.id));
      if (selected === s.id) setSelected(null);
      setDeleteTarget(null);
      await refresh();
    } catch (e) {
      setError(errorText(e));
    }
  }
  async function loadMore() {
    try {
      const next = offset + 100;
      const rows = await call<Session[]>('list_sessions', { search, offset: next });
      setSessions((list) => [...list, ...rows]);
      setOffset(next);
      setHasMore(rows.length === 100);
    } catch (e) {
      setError(errorText(e));
    }
  }
  function audit(m: Message) {
    const from = providerOf(m);
    const to = from === 'claude' ? 'gpt' : 'claude';
    if (!accounts.some((a) => a.provider === to)) {
      setError(`Add a ${nameOf(to)} account in Settings to audit this answer.`);
      return;
    }
    void send({
      mode: to,
      auditOf: m.id,
      text: `Audit the previous answer${from ? ` from ${nameOf(from)}` : ''}: find bugs, architectural problems and missing requirements, then propose a corrected version.`,
    });
  }
  async function askRewind(m: Message) {
    if (!session) return;
    try {
      const preview = await call<RewindPreview>('rewind_preview', {
        session: session.id,
        message: m.id,
      });
      setRewindTarget({ id: m.id, preview });
    } catch (e) {
      setError(errorText(e));
    }
  }
  async function doRewind() {
    if (!session || !rewindTarget) return;
    try {
      const text = await call<string>('rewind', { session: session.id, message: rewindTarget.id });
      setRewindTarget(null);
      setMessages(await call<Message[]>('get_messages', { id: session.id }));
      setDraft(text);
      await refresh();
      input.current?.focus();
    } catch (e) {
      setError(errorText(e));
    }
  }
  async function resolveLanes(m: Message, apply: boolean) {
    if (!session) return;
    try {
      await call('resolve_lanes', { session: session.id, message: m.id, apply });
      setMessages(await call<Message[]>('get_messages', { id: session.id }));
    } catch (e) {
      setError(errorText(e));
    }
  }
  async function compact(summary?: string) {
    if (!session) return false;
    try {
      const next = await call<Session>('compact_session', { id: session.id, summary });
      await refresh();
      if (selectedRef.current === session.id) {
        setSelected(next.id);
        setSheet(null);
      }
      return true;
    } catch (e) {
      composer.fail(draftKey(session.id), errorText(e));
      return false;
    }
  }
  function selectSlash(name: string) {
    setSlashDismissed(true);
    const plugin = plugins.slashCommands.find((command) => command.name === name);
    // Plugin commands only expand to prompt text, which stays editable before sending.
    setDraft(plugin ? plugin.prompt : name === 'workspace' ? '/workspace ' : '/compact');
    input.current?.focus();
  }
  useEffect(() => {
    const insert = (e: Event) => {
      setDraft(String((e as CustomEvent).detail));
      input.current?.focus();
    };
    window.addEventListener(INSERT_PROMPT, insert);
    return () => window.removeEventListener(INSERT_PROMPT, insert);
  }, [setDraft]);
  // A draft belongs to the chat it was opened in.
  useEffect(() => {
    setSheet(null);
  }, [session?.id]);
  // Approvals are per chat; the native journal pushes every change, so reload on each one.
  const [approvals, setApprovals] = useState<ApprovalSnapshot>({ requests: [], sessions: [] });
  useEffect(() => {
    let alive = true;
    let stop: (() => void) | undefined;
    const load = () => {
      if (!session) return;
      approvalSnapshot(session.id)
        .then((next) => alive && setApprovals(next))
        .catch(() => undefined);
    };
    setApprovals({ requests: [], sessions: [] });
    load();
    void onApprovalChange(() => {
      streamRevision.current++;
      load();
    }).then((off) => {
      if (alive) stop = off;
      else off();
    });
    return () => {
      alive = false;
      stop?.();
    };
  }, [session?.id]);
  /** Opens the handoff draft; the conversation text is captured now, generation stays on request. */
  function openHandoff() {
    const transcript = messages
      .map((m) => `${m.role === 'user' ? 'User' : 'Assistant'}: ${m.text}`)
      .join('\n\n')
      .slice(-30_000);
    setSheet({ kind: 'handoff', draft: Draft.handoff(localAssistant, () => transcript) });
  }
  async function openCommit() {
    if (!session) return;
    try {
      const diff = await call<string>('working_diff', { id: session.id });
      if (!diff.trim()) {
        setError('There are no uncommitted changes to describe.');
        return;
      }
      setSheet({ kind: 'commit', draft: Draft.commit(localAssistant, () => diff) });
    } catch (e) {
      setError(errorText(e));
    }
  }
  const historyTokens = useMemo(() => messages.reduce((n, m) => n + tokens(m.text), 0), [messages]);
  const attachedTokens = 0; // Arbitrary external files are not read merely to estimate context.
  const draftTokens =
    (draftEstimate?.text === draft ? draftEstimate.tokens : tokens(draft)) + attachedTokens;
  const measurement = useMemo(() => lastMeasurement(messages), [messages]);
  const contextProvider =
    mode !== 'auto' && mode !== 'both'
      ? mode
      : (measurement?.provider ??
        plan?.provider ??
        // Only certain when every connected account belongs to the same provider.
        (accounts.length > 0 && accounts.every((a) => a.provider === accounts[0].provider)
          ? accounts[0].provider
          : null));
  const promptTokens =
    promptEstimate && promptEstimate.id === session?.id ? promptEstimate.tokens : historyTokens;
  // Only Claude reports its window and CLI overhead; other providers stay a local estimate.
  const contextUse =
    contextProvider &&
    !['opencode', 'cursor', 'openaiapi', 'anthropicapi', 'googleapi'].includes(contextProvider)
      ? measureContext(
          promptTokens,
          draftTokens,
          contextWindow(contextProvider, mode === contextProvider ? model : plan?.model || ''),
          measurement?.provider === contextProvider ? measurement : null,
        )
      : null;
  const blob = /[A-Za-z0-9+/=]{4000,}/.test(draft);
  const impact =
    draftTokens + historyTokens > 60_000 ? 'High' : draftTokens > 8000 ? 'Medium' : 'Low';
  const currentSubmissions = useMemo(
    () => Object.entries(submissions).filter(([, s]) => s.sessionId === selected),
    [submissions, selected],
  );
  const visibleMessages = useMemo(() => {
    const result = [...messages];
    for (const [, submission] of currentSubmissions) {
      if (result.some((m) => m.id === submission.message.id)) continue;
      const anchor = result.findIndex((m) => m.id === submission.anchor);
      result.splice(anchor + 1, 0, submission.message);
    }
    return result;
  }, [messages, currentSubmissions]);
  const onRewindMessage = useLatestCallback((m: Message) => void askRewind(m));
  const onAuditMessage = useLatestCallback(audit);
  const onApplyLane = useLatestCallback((m: Message) => void resolveLanes(m, true));
  const onDiscardLane = useLatestCallback((m: Message) => void resolveLanes(m, false));
  const onOrchestra = useLatestCallback(orchestra);
  const onMerged = useLatestCallback(async () => {
    if (!session) return;
    const id = session.id;
    const result = await call<Message[]>('get_messages', { id });
    if (selectedRef.current === id) setMessages(result);
    await refresh();
  });
  const newChat = () => {
    setSelected(null);
    setMessages([]);
    setSidebar(false);
    input.current?.focus();
  };

  /** Actions on one conversation; the sidebar menu and the palette run the same entries. */
  const sessionCommands = (s: Session, at?: { x: number; y: number }) =>
    conversationCommands(s, at, {
      rename: (target, pos) => {
        setRenameTarget(target);
        setRenameValue(target.title);
        setRenamePos(pos);
      },
      pin: (target) => void update(target, target.title, !target.pinned),
      remove: setDeleteTarget,
    });
  function startTour() {
    tourReturn.current = { sidebar, opener: document.activeElement as HTMLElement | null };
    setSettings(false);
    setPaletteOpen(false);
    setUsageOpen(false);
    setContext(null);
    setTourStep(0);
  }
  function closeTour(completed: boolean, restore = true) {
    setTourStep(null);
    setTourSeen(true);
    try {
      localStorage.setItem(TOUR_KEY, completed ? 'completed' : 'skipped');
    } catch {
      /* The tour still closes if storage is unavailable. */
    }
    if (restore) {
      setSidebar(tourReturn.current.sidebar);
      requestAnimationFrame(() => {
        const opener = tourReturn.current.opener;
        if (opener?.isConnected && !opener.closest('[inert], .settings-panel, [role="dialog"]'))
          opener.focus();
        else input.current?.focus();
      });
    }
  }
  useEffect(() => {
    if (tourStep !== null) setSidebar(tourStep === 0);
  }, [tourStep]);
  const commands = appCommands({
    session,
    canAct: !!session && !running,
    hasMessages: messages.length > 0,
    newChat,
    newProject: () => {
      setSidebar(true);
      setProjectForm(true);
    },
    search: () => {
      setSidebar(true);
      requestAnimationFrame(() => searchInput.current?.focus());
    },
    compact: () => void compact(),
    handoff: openHandoff,
    commit: () => void openCommit(),
    usage: () => setUsageOpen(true),
    settings: openSettings,
    inspector: currentWorkspace ? () => setInspector((v) => !v) : undefined,
    access: (mode) => void changeAccessMode(mode),
    theme: setTheme,
    sessionCommands,
    tour: startTour,
  });
  useEffect(() => {
    commandsRef.current = commands;
  });

  return (
    <div className={`app-shell ${sidebar ? 'sidebar-open' : ''}`}>
      {paletteOpen && <CommandPalette commands={commands} onClose={() => setPaletteOpen(false)} />}
      <button
        ref={sidebarToggle}
        type="button"
        className="brand-tile sidebar-toggle"
        aria-label={t(sidebar ? 'Close sidebar' : 'Open sidebar')}
        title={t(sidebar ? 'Close sidebar' : 'Open sidebar')}
        aria-expanded={sidebar}
        aria-controls="conversation-sidebar"
        onClick={() => {
          setLogoPulse((pulse) => pulse + 1);
          if (sidebar) closeSidebar();
          else setSidebar(true);
        }}
      >
        <Mark small />
        {logoPulse > 0 && <span key={logoPulse} className="logo-glint" aria-hidden="true" />}
      </button>
      {sidebar && (
        <button
          className="sidebar-scrim"
          aria-label={t('Close navigation overlay')}
          tabIndex={-1}
          onClick={closeSidebar}
        />
      )}
      <aside
        id="conversation-sidebar"
        className={`sidebar ${sidebar ? 'open' : ''}`}
        aria-label={t('Conversations and projects')}
        aria-hidden={!sidebar}
        inert={!sidebar}
      >
        <div className="brand">
          <span>Lumen</span>
        </div>
        <div className="new-actions">
          <button
            className="new-chat"
            onClick={newChat}
            title={`${t('New conversation')} (Ctrl N)`}
          >
            <Plus size={15} />
            <span>{t('New conversation')}</span>
            <kbd>Ctrl N</kbd>
          </button>
          <button
            className="new-chat"
            onClick={() => setProjectForm(true)}
            title={`${t('New project')} (Ctrl P)`}
          >
            <Folder size={15} />
            <span>{t('New project')}</span>
            <kbd>Ctrl P</kbd>
          </button>
          {desktop && (
            <button
              className="new-chat import-sessions"
              onClick={() => setImporting(true)}
              title={t('Import sessions from Claude Code and ChatGPT')}
              aria-label={t('Import sessions from Claude Code and ChatGPT')}
            >
              <Download size={15} />
            </button>
          )}
        </div>
        {importing && (
          <ImportSessions
            onClose={() => setImporting(false)}
            onDone={async () => {
              setWorkspaces(await call<Workspace[]>('list_workspaces'));
              await refresh();
            }}
          />
        )}
        {projectForm && (
          <form
            className="project-form"
            onSubmit={(e) => {
              e.preventDefault();
              void createProject();
            }}
          >
            <input
              autoFocus
              aria-label={t('Project name')}
              placeholder={t('Project name')}
              maxLength={100}
              value={projectName}
              onChange={(e) => setProjectName(e.target.value)}
            />
            <button type="submit" disabled={!projectName.trim()}>
              {t('Create')}
            </button>
            <button
              type="button"
              aria-label={t('Cancel new project')}
              onClick={() => setProjectForm(false)}
            >
              <X size={14} />
            </button>
          </form>
        )}
        <label className="search">
          <Search size={15} />
          <input
            ref={searchInput}
            aria-label={t('Search conversations')}
            placeholder={t('Search conversations')}
            value={search}
            onChange={(e) => setSearch(e.target.value)}
          />
          <kbd>/</kbd>
        </label>
        <ProjectList
          workspaces={workspaces}
          filter={projectFilter}
          onRename={async (id, name) => {
            try {
              await call('rename_workspace', { id, name });
              setWorkspaces(await call<Workspace[]>('list_workspaces'));
            } catch (e) {
              setError(errorText(e));
              throw e;
            }
          }}
          onDelete={async (id) => {
            try {
              await call('delete_workspace', { id });
              if (currentWorkspaceId === id) {
                setSelected(null);
                setWorkspaceId('');
                localStorage.removeItem('lumen-workspace-id');
              }
              setProjectFilter('*');
              setWorkspaces(await call<Workspace[]>('list_workspaces'));
              await refresh();
            } catch (e) {
              setError(errorText(e));
              throw e;
            }
          }}
          onFilter={(id) => {
            setProjectFilter(id);
            if (id !== '*') {
              setWorkspaceId(id);
              localStorage.setItem('lumen-workspace-id', id);
            }
          }}
          onDropSession={(id, workspace) => {
            const s = sessions.find((s) => s.id === id);
            if (s) void moveSession(s, workspace);
          }}
        />
        <div className="session-heading">
          <span>{t('Your conversations')}</span>
          <span>
            {sessions.length}
            {hasMore ? '+' : ''}
          </span>
        </div>
        <SessionList
          sessions={sessions.filter(
            (s) => projectFilter === '*' || (s.workspaceId || '') === projectFilter,
          )}
          empty={sessions.length === 0}
          searching={!!search}
          groups={projectFilter === '*' && !search ? workspaces : undefined}
          onDropSession={(id, workspace) => {
            const s = sessions.find((s) => s.id === id);
            if (s) void moveSession(s, workspace);
          }}
          selected={selected}
          hasMore={hasMore}
          onSelect={(id) => {
            setSelected(id);
            if (window.matchMedia('(max-width: 800px)').matches) closeSidebar();
          }}
          onReorder={(id, beforeId) =>
            void call('reorder_session', { id, beforeId })
              .then(refresh)
              .catch((err) => setError(errorText(err)))
          }
          onMenu={(session, x, y, trigger) => {
            contextTrigger.current = trigger;
            setContext({ session, x, y });
          }}
          onLoadMore={() => void loadMore()}
        />
        <div className="sidebar-bottom">
          <div className="sidebar-footer-actions">
            <button
              className="usage-button"
              onClick={(e) => {
                // Open beside the button, whatever the sidebar width.
                const r = e.currentTarget.getBoundingClientRect();
                setUsagePos({
                  left: Math.max(12, Math.min(r.right + 10, window.innerWidth - 352)),
                  bottom: Math.max(12, window.innerHeight - r.bottom),
                });
                setUsageOpen((open) => !open);
              }}
              aria-expanded={usageOpen}
            >
              <Circle size={8} fill="currentColor" />
              {t('Usage')}
            </button>
            {session && (
              <ContextMeter
                use={contextUse}
                disabled={running || messages.length === 0}
                onCompact={() => void compact()}
              />
            )}
          </div>
        </div>
      </aside>

      {usageOpen && (
        <UsagePopover
          accounts={accounts}
          usage={usage}
          now={usageClock}
          position={usagePos}
          onClose={() => setUsageOpen(false)}
        />
      )}

      {context && (
        <>
          <button
            className="context-scrim"
            aria-label="Close conversation menu"
            onClick={() => setContext(null)}
          />
          <div
            className="popup context-menu"
            role="menu"
            style={{ left: context.x, top: context.y }}
            onKeyDown={(e) => {
              if (e.key === 'Escape') {
                e.preventDefault();
                e.stopPropagation();
                setContext(null);
                contextTrigger.current?.focus();
              }
            }}
          >
            {(() => {
              const [rename, pin, remove] = sessionCommands(context.session, context);
              const item = (c: Command, autoFocus = false) => (
                <button
                  key={c.id}
                  role="menuitem"
                  autoFocus={autoFocus}
                  disabled={c.available === false}
                  onClick={() => {
                    c.run();
                    setContext(null);
                  }}
                >
                  {c.label}
                </button>
              );
              return (
                <>
                  {item(rename, true)}
                  {item(pin)}
                  {workspaces.length > 0 && (
                    <label className="menu-select">
                      Move to
                      <Select
                        aria-label="Move conversation to project"
                        value={context.session.workspaceId || ''}
                        onChange={(e) => void moveSession(context.session, e.target.value)}
                      >
                        <option value="">No project</option>
                        {workspaces.map((w) => (
                          <option key={w.id} value={w.id}>
                            {w.name}
                          </option>
                        ))}
                      </Select>
                    </label>
                  )}
                  {item(remove)}
                </>
              );
            })()}
          </div>
        </>
      )}
      {renameTarget && (
        <>
          <button
            className="context-scrim"
            aria-label="Close rename"
            onClick={() => setRenameTarget(null)}
          />
          <form
            className="popup conversation-dialog rename-popover"
            role="dialog"
            aria-label="Rename conversation"
            style={{ left: renamePos.x, top: renamePos.y }}
            onKeyDown={(e) => e.key === 'Escape' && setRenameTarget(null)}
            onSubmit={(e) => {
              e.preventDefault();
              void update(renameTarget, renameValue).then(() => setRenameTarget(null));
            }}
          >
            <label>
              Conversation title
              <input
                autoFocus
                aria-label="Conversation title"
                value={renameValue}
                maxLength={100}
                onChange={(e) => setRenameValue(e.target.value)}
              />
            </label>
            <div className="rename-actions">
              <button type="button" onClick={() => setRenameTarget(null)}>
                Cancel
              </button>
              <button disabled={!renameValue.trim()}>Save</button>
            </div>
          </form>
        </>
      )}
      {agyNotice && (
        <div className="dialog-scrim">
          <div
            className="popup conversation-dialog notice-dialog"
            role="dialog"
            aria-label="Antigravity in File edits"
          >
            <strong>Antigravity can run any command</strong>
            <p>
              In File edits, Claude and ChatGPT can only edit files. Antigravity's command line
              can't run even read-only commands without permission, so Lumen lets it run every
              command without asking. It only runs as a fallback or for Orchestra subtasks.
            </p>
            <label className="notice-check">
              <input
                type="checkbox"
                checked={agyHide}
                onChange={(e) => setAgyHide(e.target.checked)}
              />
              Don't show again
            </label>
            <button
              autoFocus
              onClick={() => {
                if (agyHide) localStorage.setItem('lumen-agy-file-edits-notice', 'hidden');
                setAgyNotice(false);
              }}
            >
              OK
            </button>
          </div>
        </div>
      )}
      {deleteTarget && (
        <div className="dialog-scrim">
          <div className="popup conversation-dialog" role="dialog" aria-label="Delete conversation">
            <p>Delete "{deleteTarget.title}" and its messages?</p>
            <button onClick={() => void remove(deleteTarget)}>Delete conversation</button>
            <button onClick={() => setDeleteTarget(null)}>Cancel</button>
          </div>
        </div>
      )}
      {rewindTarget && (
        <div className="dialog-scrim">
          <div className="popup conversation-dialog" role="dialog" aria-label="Rewind">
            <p>
              <strong>Rewind to this message?</strong>
              <br />
              {rewindTarget.preview.laterMessages} message
              {rewindTarget.preview.laterMessages === 1 ? '' : 's'} will be removed
              {rewindTarget.preview.restorable
                ? ` and ${rewindTarget.preview.files.length} file${rewindTarget.preview.files.length === 1 ? '' : 's'} restored:`
                : '. No file changes to restore.'}
            </p>
            {rewindTarget.preview.restorable && (
              <ul className="rewind-files">
                {rewindTarget.preview.files.slice(0, 12).map((f) => (
                  <li key={f}>{f}</li>
                ))}
                {rewindTarget.preview.files.length > 12 && (
                  <li>…and {rewindTarget.preview.files.length - 12} more</li>
                )}
              </ul>
            )}
            <button onClick={() => void doRewind()}>Rewind</button>
            <button onClick={() => setRewindTarget(null)}>Cancel</button>
          </div>
        </div>
      )}
      <main className="workspace">
        <div className="aurora" aria-hidden="true" />
        <Topbar
          desktop={desktop}
          workspaceLabel={
            namedWorkspace?.name ||
            (currentWorkspace
              ? currentWorkspace.split(/[\\/]/).filter(Boolean).at(-1) || ''
              : t('Personal workspace'))
          }
          workspaceTitle={currentWorkspace || undefined}
          conversationTitle={session?.title || t('New conversation')}

          onChooseFolder={!session ? () => void chooseFolder() : undefined}
          folderBusy={folderBusy || running}
          onOpenSettings={() => openSettings()}
          onOpenInspector={currentWorkspace ? () => setInspector((v) => !v) : undefined}
        />
        {inspector && currentWorkspace && (
          <Suspense fallback={null}>
            <ProjectInspector
              folder={currentWorkspace}
              session={session?.id}
              onClose={() => setInspector(false)}
              onError={setError}
            />
          </Suspense>
        )}
        {renaming && session && (
          <form
            className="rename-bar"
            onSubmit={(e) => {
              e.preventDefault();
              void update(session, renameValue);
            }}
          >
            <input
              autoFocus
              aria-label="Conversation name"
              maxLength={100}
              value={renameValue}
              onChange={(e) => setRenameValue(e.target.value)}
            />
            <button className="icon-button" type="submit" aria-label="Save name">
              <Check size={17} />
            </button>
            <button
              className="icon-button"
              type="button"
              aria-label="Cancel rename"
              onClick={() => setRenaming(false)}
            >
              <X size={17} />
            </button>
          </form>
        )}

        <div className={`conversation ${visibleMessages.length ? 'has-messages' : ''}`}>
          {visibleMessages.length === 0 ? (
            <Welcome reduced={!!reduced}>
              {sessionsReady &&
                accountsReady &&
                !sessions.length &&
                !accounts.length &&
                !tourSeen &&
                tourStep === null && (
                  <div className="tour-invitation">
                    <p>{t('Your subscriptions. One place to work.')}</p>
                    <button type="button" className="text-button" onClick={startTour}>
                      {t('Take a quick tour')} <ArrowRight size={12} aria-hidden="true" />
                    </button>
                    <button
                      type="button"
                      className="text-button tour-skip"
                      onClick={() => {
                        closeTour(false, false);
                        input.current?.focus();
                      }}
                    >
                      {t('Skip tour')}
                    </button>
                  </div>
                )}
            </Welcome>
          ) : (
            <Transcript
              messages={visibleMessages}
              lastMessageId={messages.at(-1)?.id}
              sessionId={session?.id}
              bottom={bottom}
              running={running}
              busy={busy}
              readOnly={accessMode === 'read-only'}
              workspace={session?.workspace}
              accounts={accounts}
              onRewind={session ? onRewindMessage : undefined}
              onAudit={onAuditMessage}
              onApplyLane={onApplyLane}
              onDiscardLane={onDiscardLane}
              onOrchestra={onOrchestra}
              onMerged={onMerged}
              onError={setError}
            />
          )}
        </div>

        <div className="composer-region">
          <ExecutionSummary messages={visibleMessages} session={session} />
          {(composer.error || error) && (
            <ErrorBanner
              text={composer.error || error}
              label={t('Dismiss error')}
              onDismiss={() => {
                composer.dismissError();
                setError('');
              }}
            />
          )}
          {currentSubmissions
            .filter(([, s]) => s.message.delivery === 'uncertain')
            .map(([id, s]) => (
              <button key={id} className="text-button" onClick={() => void checkSubmission(id, s)}>
                {t('Check message delivery')}
              </button>
            ))}
          {session && historyTokens > 40_000 && !running && (
            <button className="compact-chip" onClick={openHandoff}>
              <Shrink size={13} />
              Long conversation · Draft a handoff and continue in a fresh session
            </button>
          )}

          {session && approvals.requests.some((r) => inboxShows(r, approvals.sessions)) && (
            <Suspense fallback={null}>
              <GatekeeperPanel
                requests={approvals.requests.filter((r) => inboxShows(r, approvals.sessions))}
                sessions={approvals.sessions}
                onDecide={decideApproval}
              />
            </Suspense>
          )}
          {session && sheet && (
            <DraftSheet
              key={sheet.kind}
              title={sheet.kind === 'commit' ? 'Commit message draft' : 'Handoff draft'}
              draft={sheet.draft}
              label={sheet.kind === 'commit' ? 'Commit message' : 'Handoff summary'}
              useLabel={sheet.kind === 'commit' ? 'Copy message' : 'Continue in a fresh session'}
              onClose={() => setSheet(null)}
              onUse={(text) => {
                if (sheet.kind === 'commit') {
                  void navigator.clipboard
                    .writeText(text)
                    .then(() => setSheet(null))
                    .catch((e) => setError(errorText(e)));
                } else void compact(text);
              }}
              footer={
                sheet.kind === 'handoff' ? (
                  <button className="text-button" onClick={() => void compact()}>
                    Continue with the built-in summary
                  </button>
                ) : null
              }
            />
          )}
          <style>
            {themeCss(plugins.themes.find((th) => `${th.plugin}/${th.id}` === pluginTheme))}
          </style>
          <div className="composer">
            {showSlash && (
              <div
                className="slash-menu"
                id="slash-menu"
                role="listbox"
                aria-label={t('Available commands')}
              >
                {slashCommands.map((command, index) => (
                  <button
                    key={command.name}
                    id={`slash-${command.name}`}
                    type="button"
                    role="option"
                    aria-selected={index === Math.min(slashIndex, slashCommands.length - 1)}
                    onMouseDown={(e) => e.preventDefault()}
                    onClick={() => selectSlash(command.name)}
                  >
                    <strong>/{command.name}</strong>
                    <span>{command.description}</span>
                  </button>
                ))}
              </div>
            )}
            <textarea
              ref={input}
              aria-label="Message"
              aria-autocomplete="list"
              aria-controls={showSlash ? 'slash-menu' : undefined}
              aria-activedescendant={
                showSlash
                  ? `slash-${slashCommands[Math.min(slashIndex, slashCommands.length - 1)].name}`
                  : undefined
              }
              placeholder={t("What's on your mind?")}
              value={draft}
              onChange={(e) => {
                setDraft(e.target.value);
                setSlashDismissed(false);
                setSlashIndex(0);
              }}
              onPaste={(e) => void pasteImage(e)}
              onKeyDown={(e) => {
                if (showSlash && !e.nativeEvent.isComposing) {
                  if (e.key === 'Escape') {
                    e.preventDefault();
                    e.stopPropagation();
                    setSlashDismissed(true);
                    return;
                  }
                  if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
                    e.preventDefault();
                    setSlashIndex(
                      (current) =>
                        (current + (e.key === 'ArrowDown' ? 1 : -1) + slashCommands.length) %
                        slashCommands.length,
                    );
                    return;
                  }
                  if ((e.key === 'Enter' && !e.shiftKey) || e.key === 'Tab') {
                    e.preventDefault();
                    selectSlash(slashCommands[Math.min(slashIndex, slashCommands.length - 1)].name);
                    return;
                  }
                }
                if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing) {
                  e.preventDefault();
                  void send();
                }
              }}
              maxLength={100000}
            />
            <Routines
              session={session?.id}
              version={routineVersion + messages.length}
              onError={setError}
            />
            <AttachmentList
              paths={attached}
              onRemove={(path) => setAttached((current) => current.filter((p) => p !== path))}
            />
            {mode !== 'auto' && mode !== 'both' && (
              <ProviderOptions
                provider={mode}
                workspace={currentWorkspace}
                visible={advanced}
                accounts={accounts}
                accountId={accountId}
                setAccountId={setAccountId}
                model={model}
                setModel={setModel}
                effort={effort}
                setEffort={setEffort}
                manage={() => openSettings('accounts')}
                refreshAccounts={loadAccounts}
                onError={setError}
                onReady={setCatalogReady}
                paused={settings}
              />
            )}
            <ComposerToolbar
              mode={mode}
              bothAvailable={
                accessMode === 'read-only' &&
                accounts.some((a) => a.provider === 'claude') &&
                accounts.some((a) => a.provider === 'gpt')
              }
              providers={[...new Set(accounts.map((a) => a.provider))]}
              onMode={(next) => {
                setMode(next);
                setAccountId('');
                setModel('');
                setEffort('');
                setCatalogReady(false);
                setAdvanced(false);
              }}
              orchestra={mode !== 'both' && !!appSettings?.orchestra}
              onOrchestraOff={() =>
                appSettings &&
                void saveSettings({ ...appSettings, orchestra: false }).catch((e) =>
                  setError(errorText(e)),
                )
              }
              workspaces={workspaces}
              workspaceId={currentWorkspaceId}
              workspaceName={namedWorkspace?.name}
              workspaceLocked={running || folderBusy}
              onWorkspace={(id) => void chooseWorkspace(id)}
              advanced={advanced}
              onAdvanced={() => setAdvanced(!advanced)}
              accessMode={accessMode}
              onAccess={(next) => void changeAccessMode(next)}
              attached={attached.length}
              onAttach={() => void attachFiles()}
              running={running}
              canSend={
                !!draft.trim() &&
                currentSubmissions.length === 0 &&
                !folderBusy &&
                (draft.trim().toLowerCase() === '/compact' ||
                  !(desktop && mode !== 'auto' && mode !== 'both' && !catalogReady))
              }
              onSend={() => {
                if (running && selected)
                  void call('cancel_run', { id: selected }).catch((e) => setError(errorText(e)));
                else void send();
              }}
            />
          </div>
          <TokenCaption tokens={draft.trim() ? draftTokens : 0} impact={impact} heavy={blob} />
        </div>
      </main>
      {settingsUsed && (
        <Suspense fallback={null}>
          <SettingsPanel
            open={settings}
            tab={settingsTab}
            onClose={() => setSettings(false)}
            error={error}
            setError={setError}
            accounts={accounts}
            refreshAccounts={loadAccounts}
            initialProvider={mode === 'gpt' ? 'gpt' : 'claude'}
            autoPolicy={autoPolicy}
            setAutoPolicy={setAutoPolicy}
            balanceUsage={balanceUsage}
            setBalanceUsage={setBalanceUsage}
            theme={theme}
            setTheme={setTheme}
            onTour={startTour}
          />
        </Suspense>
      )}
      {tourStep !== null && <GuidedTour step={tourStep} onStep={setTourStep} onClose={closeTour} />}
    </div>
  );
}
