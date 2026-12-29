import { useEffect, useRef, useState } from 'react';
import { Badge, Button, IconButton, Menu, type Tone } from '../../design/components';
import { useAppearance } from '../../design/appearance';
import { I18nProvider, systemLocale, useLocale, useT, type Locale } from '../../i18n';
import { downloadMarkdown, printPdf } from './exportChat';
import { Conversation } from '../../features/conversation/Conversation';
import { ProjectPanel } from '../../features/sessions/ProjectPanel';
import { LogoButton } from '../../brand/Logo';
import { CHATS, currentProject, inProject, sessionTitle, unfiled } from '../../features/sessions/sessions';
import { Sidebar } from '../../features/sessions/Sidebar';
import type { Language, Preferences } from '../../features/settings/General';
import { Settings } from '../../features/settings/Settings';
import { Welcome } from '../../features/welcome/Welcome';
import { Tour, tourTargets } from '../../features/welcome/Tour';
import { TourDemo } from '../../features/welcome/TourDemo';
import { WorktreeBar } from '../../features/worktree/Worktree';
import { usePluginThemeStyle } from '../../features/settings/useThemeStyle';
import { useNotifications } from './notifications';
import { isSessionActive, type Connection, type Session, type UpdateStatus } from '../../protocol/types';
import { errorText } from '../../transport/types';
import { useSyncClient, useSyncState } from '../../sync/react';
import s from './App.module.css';

const tones: Record<string, Tone> = { running: 'accent', queued: 'neutral', waiting: 'warning', interrupted: 'warning', partial: 'warning', completed: 'success', failed: 'danger', error: 'danger' };

/**
 * Desktop surface: the daemon's sessions and the selected conversation, kept in sync across
 * reconnections.
 */
export function App() {
  const [appearance, setAppearance] = useAppearance();
  const [language, chooseLanguage] = useState<Language>(() => {
    const saved = remembered('lumen.language');
    return saved === 'en' || saved === 'it' ? saved : 'system';
  });
  // Tests pin the language in the URL; otherwise the saved choice or the system's.
  const query = new URLSearchParams(location.search).get('locale');
  const locale: Locale = query === 'it' || query === 'en' ? query : language === 'system' ? systemLocale() : language;
  useEffect(() => {
    document.documentElement.lang = locale;
  }, [locale]);
  const setLanguage = (next: Language) => {
    chooseLanguage(next);
    remember('lumen.language', next === 'system' ? null : next);
  };
  return (
    <I18nProvider locale={locale}>
      <Shell preferences={{ appearance, setAppearance, language, setLanguage }} />
    </I18nProvider>
  );
}

// Per-viewer conveniences only: the daemon owns everything that matters.
function remembered(key: string): string | null {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}
function remember(key: string, value: string | null) {
  try {
    if (value === null) localStorage.removeItem(key);
    else localStorage.setItem(key, value);
  } catch {
    // Storage can be unavailable; the choice then lasts for this window only.
  }
}

function Shell({ preferences }: { preferences: Preferences }) {
  const t = useT();
  usePluginThemeStyle();
  useNotifications();
  const sync = useSyncClient();
  const sessions = useSyncState((st) => st.sessions);
  const pro = useSyncState((st) => st.license?.active);
  const locale = useLocale();
  const [exporting, setExporting] = useState(false);
  const workspaces = useSyncState((st) => st.workspaces);
  const [selected, setSelected] = useState<string | null>(() => remembered('lumen.session'));
  const [outsideList, setOutsideList] = useState<Session | null>(null);
  // A remembered conversation the daemon no longer has: asked about once, not on every update.
  const [missing, setMissing] = useState<string | null>(null);
  const [projectId, setProjectId] = useState<string | null>(() => remembered('lumen.project'));
  const [hidden, setHidden] = useState(() => remembered('lumen.sidebar') === 'hidden');
  const [details, setDetails] = useState<'project' | 'routines' | null>(null);
  const [settings, setSettings] = useState(false);
  // The conversation whose issue import is open, so switching never carries it elsewhere.
  const [importing, setImporting] = useState<string | null>(null);
  const [welcome, setWelcome] = useState<boolean | null>(null);
  const [tour, setTour] = useState<number | null>(null);
  const [inviteError, setInviteError] = useState(false);
  const tourRoot = useRef<HTMLDivElement>(null);
  const main = useRef<HTMLElement>(null);
  const onboarding = useSyncState((st) => st.onboarding);
  const rememberedProject = currentProject(workspaces, sessions, projectId);
  const synced = useSyncState((st) => st.synced);
  const showWelcome = welcome ?? (onboarding?.setup === 'pending' && !onboarding.existing);
  const tourSection = tour !== null && tourTargets[tour] === 'maintenance' ? 'maintenance' : undefined;
  useEffect(() => {
    if (!selected || !synced || selected === missing || sessions.some((s) => s.id === selected)) return;
    let live = true;
    sync.call<Session>('get_session', { id: selected }).then(
      (session) => { if (live) setOutsideList(session); },
      () => {
        if (!live) return;
        setOutsideList(null);
        setMissing(selected);
      },
    );
    return () => { live = false; };
  }, [sync, selected, synced, sessions, missing]);
  const candidate = sessions.find((x) => x.id === selected) ?? (outsideList?.id === selected ? outsideList : null);
  // A conversation moved to another project stays open: the open project follows its owner,
  // derived during the same render so the conversation is never unmounted for a frame.
  // A chat in no project opens the chats instead, once the projects are known.
  const project = (candidate && workspaces.find((w) => inProject(candidate, w))) || (candidate && synced ? null : rememberedProject);
  const session = candidate && (project ? inProject(candidate, project) : synced && unfiled(candidate, workspaces)) ? candidate : null;
  const activeId = session?.id;
  useEffect(() => {
    if (!activeId) return;
    sync.watch(activeId);
    return () => sync.unwatch(activeId);
  }, [sync, activeId]);
  // Once chosen, the open project stays put: moving or updating a conversation never switches it.
  useEffect(() => {
    // With no projects known yet, wait for the first one instead of remembering the chats view.
    const open = project?.id ?? (synced && workspaces.length > 0 ? CHATS : null);
    if (open && open !== projectId) {
      setProjectId(open);
      remember('lumen.project', open);
    }
  }, [project, projectId, synced, workspaces]);
  const connected = useSyncState((st) => st.connection.state === 'connected');
  const [error, setError] = useState<string | null>(null);
  // Bound to the conversation it is about: an export that finishes after a switch shows nothing.
  const [notice, setNotice] = useState<{ id: string; text: string } | null>(null);
  const busy = !!session && isSessionActive(session.status);
  // The tour points at the New task button and the projects, so it shows a hidden sidebar.
  const sidebarHidden = hidden && tour === null;

  const hide = (value: boolean) => {
    setHidden(value);
    remember('lumen.sidebar', value ? 'hidden' : null);
  };
  useEffect(() => {
    if (showWelcome) return;
    const onKey = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && !e.altKey && !e.shiftKey && e.key.toLowerCase() === 'b') {
        e.preventDefault();
        hide(!hidden);
      }
    };
    addEventListener('keydown', onKey);
    return () => removeEventListener('keydown', onKey);
  });

  function choose(id: string | null) {
    setSettings(false);
    // An error belongs to the conversation it came from, not to the next one.
    if (id !== selected) setError(null);
    setSelected(id);
    remember('lumen.session', id);
    if (id) remember('lumen.project', project?.id ?? CHATS);
  }

  function openProject(id: string | null) {
    setProjectId(id);
    remember('lumen.project', id);
    if (id !== project?.id) {
      setSelected(null);
      remember('lumen.session', null);
    }
  }

  // Handoff: the daemon writes a new conversation seeded with this one's goal and changes.
  async function compact(id: string) {
    setError(null);
    try {
      const next = await sync.mutate<Session>('compact_session', { id });
      choose(next.id);
      setNotice({ id: next.id, text: t.recovery.compacted(sessionTitle(next, t.untitled)) });
    } catch (e) {
      setError(String(e));
    }
  }

  // The shell asks where to save; the service writes every message with its tool calls,
  // errors and diagnostics. Cancelling the dialog changes nothing.
  async function exportConversation(target: Session) {
    setError(null);
    setNotice(null);
    try {
      const saved = await sync.call<{ path: string } | null>('export_session', { id: target.id, title: sessionTitle(target, t.untitled) });
      if (saved) setNotice({ id: target.id, text: t.exported(saved.path) });
    } catch (e) {
      setError(errorText(e));
    }
  }

  async function exportPro(scope: string, pdf: boolean, whole: boolean) {
    if (!pro || exporting) return;
    setExporting(true);
    setError(null);
    setNotice(null);
    try {
      const text = await sync.call<string>('export_markdown', { id: scope, project: whole, it: locale === 'it' });
      if (!sync.getState().license?.active) return setError(t.share.failed);
      if (pdf) printPdf(text);
      else downloadMarkdown(text);
    } catch (e) {
      setError(errorText(e).includes('Export too large') ? t.share.large : t.share.failed);
    } finally { setExporting(false); }
  }

  function closeWelcome(startTour: boolean) {
    setWelcome(false);
    setSettings(false);
    if (startTour) setTour(0);
    else requestAnimationFrame(() => main.current?.focus());
  }

  function closeTour() {
    setTour(null);
    requestAnimationFrame(() => main.current?.focus());
  }

  if (showWelcome) return <Welcome preferences={preferences} project={project} onProject={openProject} onClose={closeWelcome} />;

  return (
    <div className={s.window} data-sidebar={sidebarHidden ? 'hidden' : undefined} ref={tourRoot}>
      <div className={s.sidebarToggle}>
        <LogoButton label={hidden ? t.sidebar.show : t.sidebar.hide} onPress={() => hide(!hidden)} />
      </div>
      <div className={s.sidebarLane} inert={sidebarHidden} aria-hidden={sidebarHidden || undefined}>
        <Sidebar project={project} selected={selected} onSelect={choose} onProject={openProject} hidden={sidebarHidden} onSettings={() => setSettings(!settings)} footer={<ConnectionStatus />} />
      </div>
      <main className={s.main} ref={main} tabIndex={-1}>
        <Banners />
        {tour !== null && <Tour index={tour} onStep={setTour} root={tourRoot} onClose={closeTour} />}
        {tour === null && !settings && onboarding?.existing && onboarding.setup === 'pending' && welcome !== false && (
          <div className={s.banner} role="region" aria-labelledby="welcome-invite">
            <span id="welcome-invite">{t.welcome.invite}</span>
            <Button variant="plain" onPress={() => setWelcome(true)}>{t.welcome.reopen}</Button>
            <IconButton icon="close" label={t.welcome.dismiss} onPress={() => {
              setInviteError(false);
              void sync.updateOnboarding('skipSetup').catch(() => setInviteError(true));
            }} />
            {inviteError && <span role="alert">{t.welcome.saveError}</span>}
          </div>
        )}
        {settings || tourSection ? (
          <Settings key={tourSection ?? 'settings'} initialSection={tourSection} preferences={preferences} onClose={() => { setSettings(false); if (tourSection) closeTour(); }} onWelcome={() => { setTour(null); setWelcome(true); }} onTour={() => { setSettings(false); setTour(0); }} />
        ) : session ? (
          <>
            <header className={s.header}>
              <h1>{sessionTitle(session, t.untitled)}</h1>
              <StatusBadge status={session.status} />
              <span className={s.spacer} />
              <IconButton icon="folder" label={t.project.open} onPress={() => setDetails(details === 'project' ? null : 'project')} />
              <Menu
                label={t.moreActions}
                items={[
                  { id: 'issues', label: t.issue.menu, isDisabled: !connected },
                  { id: 'compact', label: t.recovery.compact, isDisabled: !connected || busy },
                  { id: 'routines', label: t.routines.title },
                  { id: 'export', label: t.exportConversation, isDisabled: !connected },
                  ...(pro ? [
                    { id: 'md', label: t.share.chatMd, isDisabled: !connected || exporting },
                    { id: 'pdf', label: t.share.chatPdf, isDisabled: !connected || exporting },
                    { id: 'project-md', label: t.share.projectMd, isDisabled: !connected || exporting || !project },
                    { id: 'project-pdf', label: t.share.projectPdf, isDisabled: !connected || exporting || !project },
                  ] : []),
                ]}
                onAction={(id) => {
                  if (id === 'issues') setImporting(session.id);
                  else if (id === 'routines') setDetails(details === 'routines' ? null : 'routines');
                  else if (id === 'export') void exportConversation(session);
                  else if (id === 'compact') void compact(session.id);
                  else if (id === 'md' || id === 'pdf') void exportPro(session.id, id === 'pdf', false);
                  else if (project && (id === 'project-md' || id === 'project-pdf')) void exportPro(project.id, id === 'project-pdf', true);
                }}
              />
            </header>
            {/* Shown for work on a branch or pull request the user named, and for worktrees left by 0.25. */}
            <WorktreeBar key={session.id} session={session} />
            {exporting && <span role="status">{t.loading}</span>}
            {error && (
              <p className={s.headerError} role="alert">
                {error}
              </p>
            )}
            {notice?.id === session.id && (
              <p className={s.headerNotice} role="status">
                {notice.text}
              </p>
            )}
            <div className={s.body}>
              <div className={s.column}>
                <Conversation key={session.id} session={session} importing={importing === session.id} onImportDone={() => setImporting(null)} />
              </div>
              {details && <ProjectPanel key={details === 'routines' ? session.id : project?.folder ?? session.workspace} session={session} folder={project?.folder ?? session.workspace} routines={details === 'routines'} onClose={() => setDetails(null)} />}
            </div>
          </>
        ) : (
          tour !== null ? <TourDemo /> : <p className={s.empty}>{project ? t.chooseSession : t.sidebar.noChats}</p>
        )}
      </main>
    </div>
  );
}

function StatusBadge({ status }: { status: string }) {
  const t = useT();
  return <Badge tone={tones[status] ?? 'neutral'}>{t.status[status] ?? status}</Badge>;
}

function ConnectionStatus() {
  const t = useT();
  const connection = useSyncState((st) => st.connection);
  return (
    <p className={s.connection} role="status" data-state={connection.state}>
      <span className={s.dot} aria-hidden="true" />
      {t.connection[connection.state]}
    </p>
  );
}

function Banners() {
  const t = useT();
  const sync = useSyncClient();
  const connection = useSyncState((st) => st.connection);
  const stopping = useSyncState((st) => st.stopping);
  const unconfirmed = useSyncState((st) => st.unconfirmed);
  const synced = useSyncState((st) => st.synced);
  const sessions = useSyncState((st) => st.sessions);
  const error = useSyncState((st) => st.error);
  const update = useSyncState((st) => st.update);
  const [later, setLater] = useState<string | null>(null);
  const [installing, setInstalling] = useState(false);
  const [updateError, setUpdateError] = useState<string | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [kept, setKept] = useState<string[] | null>(null);
  // A Go back that could not finish at startup: the shell kept the current data and says why.
  useEffect(() => {
    sync.call<UpdateStatus>('update_status').then((st) => {
      setProblem(st.problem);
      setKept(st.kept ?? null);
      sync.seedUpdate(st.available);
    }, () => {});
  }, [sync]);
  return (
    <div className={s.banners}>
      <ConnectionBanner connection={connection} stale={!synced && sessions.length > 0} />
      {problem && (
        <div className={s.banner} data-tone="warning" role="alert">
          <span>{t.banner.goBackFailed(problem)}</span>
          <Button variant="secondary" onPress={() => setProblem(null)}>
            {t.banner.checked}
          </Button>
        </div>
      )}
      {kept && kept.length > 0 && (
        <div className={s.banner} data-tone="warning" role="status">
          <span>{t.banner.kept(kept[0].replace(/[\\/][^\\/]+$/, ''))}</span>
          <Button variant="secondary" onPress={() => setKept(null)}>
            {t.banner.checked}
          </Button>
        </div>
      )}
      {update && later !== update.version && (
        <div className={s.banner} role="status">
          <span>{updateError ?? t.banner.update(update.version)}</span>
          <Button variant="secondary" onPress={() => setLater(update.version)}>
            {t.banner.later}
          </Button>
          <Button
            variant="primary"
            isDisabled={installing}
            onPress={() => {
              setInstalling(true);
              setUpdateError(null);
              // On success the app restarts; only a failure comes back here.
              sync
                .call(update.installable ? 'update_install' : 'update_open_page')
                .catch((e) => setUpdateError(errorText(e)))
                .finally(() => setInstalling(false));
            }}
          >
            {t.banner.updateNow}
          </Button>
        </div>
      )}
      {error && connection.state === 'connected' && (
        <div className={s.banner} data-tone="warning" role="alert">
          <span>{t.banner.syncError(error)}</span>
          <Button variant="secondary" onPress={() => void sync.resync()}>
            {t.banner.retry}
          </Button>
        </div>
      )}
      {stopping && <p className={s.banner} data-tone="warning">{t.banner.stopping}</p>}
      {unconfirmed.map((u) => (
        <div key={u.id} className={s.banner} data-tone="warning" role="alert">
          <span>{t.banner.unconfirmed}</span>
          <Button variant="secondary" onPress={() => sync.acknowledge(u.id)}>
            {t.banner.checked}
          </Button>
        </div>
      ))}
    </div>
  );
}

function ConnectionBanner({ connection, stale }: { connection: Connection; stale: boolean }) {
  const t = useT();
  const sync = useSyncClient();
  const [repairing, setRepairing] = useState(false);
  const [repairError, setRepairError] = useState<string | null>(null);
  // The shell restarts the service itself: this works while the service cannot answer.
  const repair = (
    <>
      <Button
        variant="secondary"
        isDisabled={repairing}
        onPress={() => {
          setRepairing(true);
          setRepairError(null);
          sync
            .call('restart_service')
            .catch((e) => setRepairError(errorText(e)))
            .finally(() => setRepairing(false));
        }}
      >
        {t.banner.repair}
      </Button>
      {repairError && <span role="alert">{repairError}</span>}
    </>
  );
  if (connection.state === 'mismatch')
    return (
      <div className={s.banner} data-tone="warning" role="alert">
        <span>{t.banner.mismatch}</span>
        {repair}
      </div>
    );
  if (connection.state === 'failed')
    return (
      <div className={s.banner} data-tone="danger" role="alert" title={connection.detail}>
        <span>
          {t.banner.failed} {connection.detail}
        </span>
        {repair}
      </div>
    );
  if (connection.state === 'reconnecting' || (connection.state === 'connected' && stale)) return <p className={s.banner}>{t.banner.stale}</p>;
  return null;
}
