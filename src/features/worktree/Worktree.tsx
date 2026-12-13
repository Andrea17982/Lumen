import { useEffect, useRef, useState } from 'react';
import { Button, ConfirmDialog } from '../../design/components';
import { useT } from '../../i18n';
import { isSessionActive, type Session } from '../../protocol/types';
import { useSyncClient, useSyncState } from '../../sync/react';
import { visibleText } from '../attention/requests';
import s from './Worktree.module.css';

interface WorktreeStatus {
  branch: string;
  path: string;
  ahead: number;
  dirty: boolean;
  base: string;
  upstream: string;
  blocked: string | null;
  pr: { url: string; watching: boolean; rounds: number; last: string; ready: boolean } | null;
}

const WATCH_REFRESH_MS = 30_000;

/**
 * A large task runs on its own branch in its own worktree. The bar says so and offers the ways out:
 * apply the changes to the project folder, undo (return to the project and keep the task files),
 * or, when enabled in Settings, publish a pull request.
 */
export function WorktreeBar({ session, publishing: canPublish }: { session: Session; publishing: boolean }) {
  const t = useT();
  const sync = useSyncClient();
  const [status, setStatus] = useState<WorktreeStatus | null>(null);
  const [discard, setDiscard] = useState(false);
  const [apply, setApply] = useState(false);
  const [applying, setApplying] = useState(false);
  const [applied, setApplied] = useState(false);
  const applyingRef = useRef(false);
  const [publishing, setPublishing] = useState(false);
  const [configure, setConfigure] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const busy = isSessionActive(session.status);
  // An action whose outcome was not confirmed blocks another one that changes the task.
  const unconfirmed = useSyncState((st) => st.unconfirmed.some((u) => u.sessionId === session.id));
  const publishingRef = useRef(false);
  const discardingRef = useRef(false);
  const [discarding, setDiscarding] = useState(false);
  // Reads overlap (a conversation change, the poll, the read after Merge): only the newest
  // one is shown, so an older reply cannot bring back a Merge that was withdrawn.
  const reads = useRef(0);
  const load = (quiet = false) => {
    const read = ++reads.current;
    return sync.call<WorktreeStatus | null>('task_worktree_status', { id: session.id, preview: false }).then(
      (next) => {
        if (read === reads.current) setStatus(next);
      },
      (e) => {
        // A failed background read stays quiet: the next one a minute later tries again.
        if (read === reads.current && !quiet) setError(visibleText(String(e)));
      },
    );
  };
  // Read again whenever the conversation changes state: a turn may have started or ended the branch.
  useEffect(() => {
    void load();
  }, [sync, session.id, session.status, session.workspace]);
  // The watcher looks at the pull request every minute without a conversation event, so a
  // followed pull request is read again on the same rhythm: Merge appears when it is ready.
  const watching = status?.pr?.watching ?? false;
  useEffect(() => {
    if (!watching) return;
    const timer = setInterval(() => void load(true), WATCH_REFRESH_MS);
    return () => clearInterval(timer);
  }, [sync, session.id, watching]);
  if (!status) {
    if (error) return <p className={s.error} role="alert">{error}</p>;
    // The bar goes once the changes are in the project folder; this line says so.
    return applied ? <p className={s.quiet} role="status">{t.worktree.applied}</p> : null;
  }
  const undo = () => {
    if (discardingRef.current) return;
    if (busy || unconfirmed) {
      setDiscard(false);
      setError(t.worktree.wait);
      return;
    }
    discardingRef.current = true;
    setDiscarding(true);
    setError(null);
    sync.mutate('discard_task', { id: session.id }).then(
      () => {
        // A poll that started before the discard must not bring the bar back.
        reads.current++;
        setStatus(null);
      },
      (e) => setError(visibleText(String(e))),
    ).finally(() => {
      discardingRef.current = false;
      setDiscarding(false);
    });
  };
  const applyToFolder = () => {
    if (applyingRef.current) return;
    if (busy || unconfirmed) {
      setApply(false);
      setError(t.worktree.wait);
      return;
    }
    applyingRef.current = true;
    setApplying(true);
    setError(null);
    sync.mutate('apply_task', { id: session.id }).then(
      () => {
        // A poll that started before Apply must not bring the bar back.
        reads.current++;
        setApplied(true);
        setStatus(null);
      },
      (e) => setError(String(e).includes('cannot be applied cleanly') ? t.worktree.conflict : visibleText(String(e))),
    ).finally(() => {
      applyingRef.current = false;
      setApplying(false);
    });
  };
  async function publish() {
    if (publishingRef.current) return;
    publishingRef.current = true;
    setPublishing(true);
    setConfigure(null);
    setError(null);
    try {
      const preview = await sync.call<WorktreeStatus | null>('task_worktree_status', { id: session.id, preview: true });
      if (!preview) return setStatus(null);
      if (preview.blocked) {
        setConfigure(visibleText(preview.blocked));
        return;
      }
      await sync.mutate('publish_task', { id: session.id, base: preview.base, title: session.title.trim() || preview.upstream, body: '' });
      await load();
    } catch (e) {
      setError(visibleText(String(e)));
    } finally {
      publishingRef.current = false;
      setPublishing(false);
    }
  }
  const working = busy || publishing || discarding || applying || unconfirmed;
  return (
    <div className={s.bar} role="region" aria-label={t.worktree.label} data-tour-target="task">
      <span className={s.branch}>
        {t.worktree.on}
        <code>{visibleText(status.branch)}</code>
      </span>
      <span className={s.quiet}>{status.ahead === 0 && status.dirty ? t.worktree.uncommitted : t.worktree.commits(status.ahead)}</span>
      <span className={s.spacer} />
      {status.pr ? (
        <PullRequest session={session} status={status} onChange={() => void load()} onStart={() => setError(null)} onError={(e) => setError(visibleText(String(e)))} />
      ) : (
        <>
          <Button variant="primary" isDisabled={working} onPress={() => setApply(true)}>
            {t.worktree.apply}
          </Button>
          {canPublish && (
            <Button variant="secondary" isDisabled={working} onPress={() => void publish()}>
              {t.worktree.publish}
            </Button>
          )}
        </>
      )}
      <Button variant="plain" isDisabled={working} onPress={() => setDiscard(true)}>
        {t.worktree.discard}
      </Button>
      {error && (
        <p className={s.error} role="alert">
          {error}
        </p>
      )}
      {configure && <p className={s.error} role="alert">{t.worktree.configure} {configure}</p>}
      <ConfirmDialog isOpen={apply} onOpenChange={setApply} title={t.worktree.applyTitle} body={t.worktree.applyBody} confirmLabel={t.worktree.apply} cancelLabel={t.cancel} onConfirm={applyToFolder} />
      <ConfirmDialog isOpen={discard} onOpenChange={setDiscard} title={t.worktree.discardTitle} body={status.pr?.watching ? `${t.worktree.discardBody(visibleText(status.path))} ${t.worktree.discardPr(visibleText(status.pr.url))}` : t.worktree.discardBody(visibleText(status.path))} confirmLabel={t.worktree.discard} cancelLabel={t.cancel} onConfirm={undo} />
    </div>
  );
}

function PullRequest({ session, status, onChange, onStart, onError }: { session: Session; status: WorktreeStatus; onChange: () => void; onStart: () => void; onError: (e: unknown) => void }) {
  const t = useT();
  const sync = useSyncClient();
  const pr = status.pr!;
  const [confirm, setConfirm] = useState(false);
  const [merging, setMerging] = useState(false);
  const pressed = useRef(false);
  // An action whose outcome was not confirmed blocks another irreversible one until it is reviewed.
  const unconfirmed = useSyncState((st) => st.unconfirmed.some((u) => u.sessionId === session.id));
  const busy = isSessionActive(session.status) || merging;
  // The merge is external and cannot be undone: it happens only here, after confirmation.
  // Either way the bar reads the daemon again, so a withdrawn readiness hides Merge.
  const merge = () => {
    if (pressed.current) return;
    if (busy || unconfirmed) {
      setConfirm(false);
      onError(t.worktree.wait);
      return;
    }
    pressed.current = true;
    setMerging(true);
    onStart();
    sync
      .mutate('merge_task_pr', { id: session.id })
      .catch(onError)
      .finally(() => {
        pressed.current = false;
        setMerging(false);
        onChange();
      });
  };
  return (
    <span className={s.pr}>
      <button type="button" className={s.link} onClick={() => void sync.call('open_response_link', { folder: session.workspace, href: pr.url }).catch(onError)}>
        {t.worktree.pr}
      </button>
      <span className={s.quiet} role="status" title={pr.watching ? t.worktree.watching : undefined}>
        {[pr.ready ? t.worktree.ready : visibleText(pr.last), pr.rounds ? t.worktree.rounds(pr.rounds) : ''].filter(Boolean).join(' · ')}
      </span>
      {pr.ready && (
        <Button variant="secondary" isDisabled={busy || unconfirmed} onPress={() => setConfirm(true)}>
          {t.worktree.merge}
        </Button>
      )}
      <ConfirmDialog isOpen={confirm} onOpenChange={setConfirm} title={t.worktree.mergeTitle} body={t.worktree.mergeBody(visibleText(status.upstream), visibleText(status.base))} confirmLabel={t.worktree.merge} cancelLabel={t.cancel} onConfirm={merge} />
      {pr.watching && (
        <Button variant="plain" isDisabled={busy} onPress={() => void sync.call('stop_watching_task', { id: session.id }).then(onChange, onError)}>
          {t.worktree.stopWatching}
        </Button>
      )}
    </span>
  );
}
