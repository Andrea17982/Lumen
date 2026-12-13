import { useEffect, useId, useMemo, useRef, useState } from 'react';
import { Button } from '../../design/components';
import { Icon } from '../../design/icons';
import { useLocale, useT } from '../../i18n';
import { formatDate, formatTime } from '../../i18n/format';
import type { Locale } from '../../i18n';
import { isSessionActive, type Answers, type Session } from '../../protocol/types';
import { useSyncClient, useSyncState } from '../../sync/react';
import { openQuestions, recovery, shown, visibleText, type Recovery } from './requests';
import { ApprovalCard } from './ApprovalCard';
import { QuestionCard } from './QuestionCard';
import { AutoChoiceCard } from './AutoChoiceCard';
import { autoChoiceOf } from './quota';
import s from './Attention.module.css';

const EMPTY: never[] = [];

/**
 * What the agent is waiting for in this session: Gatekeeper approvals and native questions.
 * Sits above the composer; nothing here decides anything without the user's action.
 */
export function Attention({ session, choosing, onChoose, onPick }: { session: Session; choosing?: boolean; onChoose?: (message: string) => void; onPick?: (requestId: string) => void }) {
  const t = useT();
  const sync = useSyncClient();
  const approvals = useSyncState((st) => st.approvals[session.id]);
  const pending = useSyncState((st) => st.questions);
  const messages = useSyncState((st) => st.transcripts[session.id]?.messages) ?? EMPTY;
  const questions = useMemo(() => openQuestions(messages, pending), [messages, pending]);
  const requests = approvals?.requests ?? EMPTY;
  const stopped = useMemo(() => recovery(messages, session.status), [messages, session.status]);
  const last = messages.at(-1);

  // Requests seen open here stay as an outcome line until the turn ends.
  const seen = useRef(new Set<string>());
  const active = isSessionActive(session.status);
  for (const r of requests) if (r.status === 'pending') seen.current.add(r.id);
  useEffect(() => {
    if (!active) seen.current.clear();
  }, [active]);
  const visible = shown(requests, active ? seen.current : new Set(), session.id);
  // The daemon marks a reply to a change request that ran Read only; the offer ends once allowed.
  const offerEdits = session.status === 'completed' && session.accessMode === 'read-only' && last?.role === 'assistant' && last.activity.some((a) => a.kind === 'read-only-edit');

  // The countdown is the only timer, and only while something is open.
  const [now, setNow] = useState(Date.now);
  const counting = visible.some((r) => r.status === 'pending');
  useEffect(() => {
    if (!counting) return;
    setNow(Date.now());
    const id = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(id);
  }, [counting]);

  if (!approvals?.error && visible.length === 0 && questions.length === 0 && (!stopped || choosing) && !offerEdits) return null;
  return (
    <section className={s.attention} aria-label={t.attention.label}>
      {approvals?.error && (
        <p className={s.warning} role="alert">
          {t.attention.journal(approvals.error)}
        </p>
      )}
      {visible.map((request) => (
        <ApprovalCard
          key={request.id}
          request={request}
          sessions={approvals?.sessions ?? EMPTY}
          now={now}
          onDecide={(action, note) => sync.decide({ requestId: request.id, scope: request.scope, action, note })}
        />
      ))}
      {questions.map((q) => {
        const answer = (answers: Answers) => sync.answer(session.id, q.request.id, answers);
        const choice = autoChoiceOf(q.request);
        // While the composer offers the other models, the card waits there instead.
        if (choice) return choosing ? null : <AutoChoiceCard key={q.request.id} request={q.request} choice={choice} state={q.state} onAnswer={answer} onChoose={onPick} />;
        return (
        <QuestionCard
          key={q.request.id}
          request={q.request}
          state={q.state}
          onAnswer={answer}
          onOpenSignIn={() => sync.call('open_connector_url', { id: q.request.id }, session.id)}
        />
        );
      })}
      {offerEdits && <EditsOffer key={last.id} session={session} />}
      {/* A new key per offer: the one-press latch of one action never disables the next one. */}
      {stopped && !choosing && <RecoveryCard key={stopped.kind === 'quota' ? `quota:${stopped.messageId}` : stopped.kind === 'scheduled' ? `scheduled:${stopped.at}` : stopped.kind} recovery={stopped} session={session} onChoose={onChoose} />}
    </section>
  );
}

/** One press switches the conversation to File edits; the user then sends the go-ahead. */
function EditsOffer({ session }: { session: Session }) {
  const t = useT();
  const sync = useSyncClient();
  const [working, setWorking] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const allow = () => {
    setWorking(true);
    setError(null);
    sync
      .call('set_session_access_mode', { id: session.id, mode: 'file-edits' })
      .then(
        () => {
          // The offer goes once the session reads File edits; the go-ahead is typed next.
          document.querySelector<HTMLTextAreaElement>('main form textarea')?.focus();
          // A failed refresh is caught up by the event stream; the switch itself succeeded.
          sync.resync().catch(() => {});
        },
        (e) => setError(visibleText(String(e))),
      )
      .finally(() => setWorking(false));
  };
  return (
    <div className={s.card}>
      <div className={s.head}>
        <Icon name="info" />
        <p className={s.reason} role="status">
          {t.attention.readOnly}
        </p>
        <Button variant="primary" isDisabled={working} onPress={allow}>
          {t.attention.allowEdits}
        </Button>
      </div>
      {error && (
        <p className={s.error} role="alert">
          {error}
        </p>
      )}
    </div>
  );
}

function when(locale: Locale, ms: number) {
  const today = new Date().toDateString() === new Date(ms).toDateString();
  return today ? formatTime(locale, ms) : `${formatDate(locale, ms)} ${formatTime(locale, ms)}`;
}

/** After a reply stopped: resume once at the quota reset on request, or say nothing continued. */
function RecoveryCard({ recovery, session, onChoose }: { recovery: Recovery; session: Session; onChoose?: (message: string) => void }) {
  const t = useT();
  const locale = useLocale();
  const sync = useSyncClient();
  const [working, setWorking] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const sending = useRef(false);
  const blocked = useSyncState((st) => st.unconfirmed.some((u) => u.sessionId === session.id));
  const help = useId();
  const run = (command: string, args: Record<string, unknown>) => {
    if (sending.current) return;
    sending.current = true;
    setWorking(true);
    setError(null);
    sync.call(command, args).catch((e) => {
      setError(visibleText(String(e)));
      sending.current = false;
      setWorking(false);
    });
  };
  return (
    <div className={s.card}>
      {recovery.kind === 'interrupted' ? (
        <>
          <p className={s.reason}>{recovery.nothingRan ? t.recovery.nothingRan : t.recovery.interrupted}</p>
          {!recovery.nothingRan && <p className={s.meta}>{t.recovery.interruptedHelp}</p>}
        </>
      ) : recovery.kind === 'scheduled' ? (
        <div className={s.head}>
          <Icon name="info" />
          <p className={s.reason}>{t.recovery.quotaScheduled(when(locale, recovery.at))}</p>
          <Button variant="secondary" isDisabled={working} onPress={() => run('cancel_run', { id: session.id })}>
            {t.recovery.cancelScheduled}
          </Button>
        </div>
      ) : (
        <>
          <div className={s.actions}>
            {recovery.resume && (
              <Button variant="primary" aria-describedby={`${help}-resume`} isDisabled={working || blocked} onPress={() => run('resume_at_reset', { id: session.id, message: recovery.messageId })}>
                {(recovery.resume.estimated ? t.recovery.quotaResetEstimated : t.recovery.quotaReset)(when(locale, recovery.resume.at))}
              </Button>
            )}
            {onChoose && (
              <Button variant={recovery.resume ? 'secondary' : 'primary'} isDisabled={working || blocked} onPress={() => onChoose(recovery.messageId)}>
                {t.recovery.chooseModel}
              </Button>
            )}
          </div>
          {recovery.resume && (
            <p id={`${help}-resume`} className={s.meta}>
              {t.recovery.quotaHelp}
            </p>
          )}
        </>
      )}
      {error && (
        <p className={s.error} role="alert">
          {error}
        </p>
      )}
    </div>
  );
}
