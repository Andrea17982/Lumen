import { createContext, memo, useContext, useEffect, useMemo, useRef, useState } from 'react';
import { daemonText, lumenText, useT } from '../../i18n';
import { Icon } from '../../design/icons';
import type { Catalog } from '../../i18n/en';
import type { Activity, Message } from '../../protocol/types';
import { filesOf, opening, partsOf, stepBody, stepTitle, type MessageParts } from './activity';
import { blocks, StreamingBlocks } from './blocks';
import { CodeBlock, Markdown } from './Markdown';
import { NoGitCard, OrchestraCard } from '../orchestra/Orchestra';
import { autoChoiceLabel, autoChoiceOf, quotaText, switchText, type QuotaStop } from '../attention/quota';
import { orchestraOf } from '../orchestra/state';
import { visibleText } from '../attention/requests';
import { Notes } from './Notes';
import { RewindButton } from './Rewind';
import s from './Conversation.module.css';

/** What a message needs from its conversation: where it lives and how to ask the daemon. */
export interface ConversationHost {
  sessionId: string;
  folder: string;
  call<T>(command: string, args: Record<string, unknown>): Promise<T>;
}
export const ConversationContext = createContext<ConversationHost | null>(null);
const useHost = () => useContext(ConversationContext)!;

/**
 * One message. Memoized on the message object: the store replaces only the object that changed,
 * so a streamed token re-renders the live reply and nothing else.
 */
export const MessageView = memo(function MessageView({ message, live }: { message: Message; live: boolean }) {
  const t = useT();
  const parts = useMemo(() => partsOf(message), [message]);
  // While the turn runs, an open Auto choice is asked on its card above the composer only.
  const asked = useMemo(() => (live ? parts.asked.filter((a) => a.result || !autoChoiceOf(a.request)) : parts.asked), [parts.asked, live]);
  const orchestra = useMemo(() => orchestraOf(message), [message.activity]);
  const host = useHost();
  const user = message.role === 'user';
  return (
    <article id={`message-${message.id}`} className={s.message} data-role={message.role} aria-label={`${user ? t.you : t.appName}: ${opening(parts.answer)}`}>
      <h2 id={`author-${message.id}`} className={s.author}>
        {user ? t.you : t.appName}
        {parts.model && <span className={s.model}>{daemonText(t, parts.model)}</span>}
      </h2>
      {parts.why && <p className={s.why}>{t.composer.why(daemonText(t, parts.why))}</p>}
      {parts.attachments.length > 0 && (
        <ul className={s.attachments} aria-label={t.conversationText.attachments}>
          {parts.attachments.map((a) => (
            <li key={a}>{a}</li>
          ))}
        </ul>
      )}
      {parts.reasoning && (
        <details className={s.reasoning}>
          <summary>
            <Icon name="chevron" size={10} />
            {live && !parts.answer ? t.conversationText.thinking : t.conversationText.reasoning}
          </summary>
          <p>{parts.reasoning}</p>
        </details>
      )}
      {orchestra && <OrchestraCard sessionId={host.sessionId} message={message} state={orchestra} />}
      {message.activity.some((a) => a.kind === 'orchestra-nogit') && <NoGitCard sessionId={host.sessionId} />}
      {parts.steps.length > 0 && <Steps message={message} steps={parts.steps} live={live} />}
      {asked.length > 0 && <Asked asked={asked} />}
      {user ? <p className={s.userText}>{parts.answer}</p> : <Answer text={parts.answer} live={live} />}
      {user && (
        <div className={s.messageActions}>
          <RewindButton messageId={message.id} />
        </div>
      )}
      {!user && !live && parts.answer && !orchestra && <Notes sessionId={host.sessionId} message={message} />}
      {parts.images.map((path) => (
        <WorkspaceImage key={path} path={path} />
      ))}
      {parts.notices.map((reason, i) => (
        <p key={i} className={s.notice} role="note">
          {t.conversationText.autopilotStopped(reason)}
        </p>
      ))}
      {parts.boundaries.map((reason, i) => (
        <p key={i} className={s.notice} role="note">
          {t.conversationText.boundary(reason)}
        </p>
      ))}
      {parts.quota && <QuotaNote stop={parts.quota} />}
      {/* A stop stays visible in history, in the reader's language. */}
      {parts.errors.map((e, i) => (
        <p key={i} className={s.error} role="note">
          {e.trim() === 'Cancelled' ? t.status.cancelled : daemonText(t, e)}
        </p>
      ))}
    </article>
  );
});

/** Why the reply stopped on a quota, in the user's language; the provider's own words follow. */
function QuotaNote({ stop }: { stop: QuotaStop }) {
  const t = useT();
  const { summary, detail } = quotaText(t, stop);
  return (
    <div className={s.notice} role="note">
      <p>{summary}</p>
      {detail && <p className={s.noticeDetail}>{detail}</p>}
    </div>
  );
}

/** The model the user picked instead of Auto's choice, from the saved answer. */
function pickedLabel(t: Catalog, route: string | undefined): string {
  try {
    const value: unknown = route ? JSON.parse(route) : null;
    if (value && typeof value === 'object' && typeof (value as { model?: unknown }).model === 'string') {
      const { model, effort } = value as { model: string; effort?: unknown };
      return autoChoiceLabel(t, { modelName: model, effort: typeof effort === 'string' ? effort : '' });
    }
  } catch {
    // A malformed answer still reads as a change of model.
  }
  return t.autoChoice.another;
}

/** What the agent asked and what it was told. Open questions are answered above the composer. */
function Asked({ asked }: { asked: MessageParts['asked'] }) {
  const t = useT();
  return (
    <dl className={s.asked}>
      {asked.flatMap(({ request, result }, index) => {
        const choice = autoChoiceOf(request);
        if (choice) {
          // Auto's choice reads as what ran: kept, or the model picked instead. A pick the daemon
          // refused is followed by another card, so it reads as asked again.
          const refused = asked.slice(index + 1).some((later) => later.request.kind === 'auto-choice');
          // An open choice reaches here only after the turn ended without an answer (a restart).
          const answer = !result ? t.attention.closed : result.cancelled ? t.status.cancelled : result.answers.choice?.[0] === 'Use' ? t.autoChoice.used : refused ? t.autoChoice.refused : t.autoChoice.chose(pickedLabel(t, result.answers.route?.[0]));
          return [
            <div key={request.id}>
              <dt>{t.autoChoice.choice(autoChoiceLabel(t, choice), visibleText(choice.account))}</dt>
              <dd>{answer}</dd>
            </div>,
          ];
        }
        return request.questions.map((q) => {
          const quota = request.kind === 'quota-fallback' ? request.quota : undefined;
          const word = (answer: string) => (quota && Object.hasOwn(t.quota.options, answer) ? t.quota.options[answer] : answer);
          const answer = result?.cancelled ? t.attention.closed : result ? (result.answers[q.id]?.map(word).join(', ') ?? (q.secret ? t.attention.notSaved : '—')) : '…';
          return (
            <div key={`${request.id}:${q.id}`}>
              <dt>{quota ? switchText(t, quota) : q.question}</dt>
              <dd>{answer}</dd>
            </div>
          );
        });
      })}
    </dl>
  );
}

function Answer({ text: written, live }: { text: string; live: boolean }) {
  const t = useT();
  // A streaming reply stays exactly as it arrives; a finished one shows Lumen's own lines translated.
  // An Orchestra plan arrives whole while the turn is still live, so it is translated too.
  const text = live && !written.startsWith('**Orchestra plan') ? written : lumenText(t, written);
  const stream = useRef<StreamingBlocks | null>(null);
  if (live && !stream.current) stream.current = new StreamingBlocks();
  const list = live ? stream.current!.update(text) : blocks(text);
  if (!text) return null;
  return <Markdown blocks={list} />;
}

function Steps({ message, steps, live }: { message: Message; steps: Activity[]; live: boolean }) {
  const t = useT();
  const last = steps.at(-1)!;
  // The list mounts on open: thousands of closed rows were most of a long transcript's cost.
  const [open, setOpen] = useState(false);
  return (
    <details className={s.steps} onToggle={(e) => setOpen(e.currentTarget.open)}>
      <summary>
        <Icon name="chevron" size={10} />
        <span>{t.activities(steps.length)}</span>
        {live && <span className={s.current}>{label(t, last.kind)}: {stepTitle(last).detail}</span>}
      </summary>
      {open && (
        <ol>
          {steps.map((step, i) => (
            <Step key={i} message={message} step={step} />
          ))}
        </ol>
      )}
    </details>
  );
}

function label(t: Catalog, kind: string) {
  return t.kinds[kind] ?? kind;
}

function Step({ message, step }: { message: Message; step: Activity }) {
  const t = useT();
  const title = stepTitle(step);
  // Outputs mount only when opened.
  const [open, setOpen] = useState(false);
  return (
    <li>
      <details className={s.step} onToggle={(e) => setOpen(e.currentTarget.open)}>
        <summary>
          <Icon name="chevron" size={10} />
          <span className={s.kind}>{label(t, step.kind)}</span>
          <span className={s.stepDetail}>{title.detail}</span>
        </summary>
        {open && (step.kind === 'file' ? <FileChanges step={step} /> : <StepBody message={message} step={step} />)}
      </details>
    </li>
  );
}

/** Bounded output shows what arrived and fetches the rest only on request. */
function StepBody({ message, step }: { message: Message; step: Activity }) {
  const t = useT();
  const host = useHost();
  const [full, setFull] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const text = full ?? stepBody(step);
  return (
    <div className={s.stepBody}>
      <CodeBlock code={text} />
      {step.detail && full === null && (
        <p className={s.truncated}>
          {t.conversationText.truncated(step.detail.totalLines)}
          <button
            type="button"
            onClick={() =>
              host.call<string>('activity_detail', { id: host.sessionId, message: message.id, digest: step.detail!.digest }).then(setFull, (e) =>
                setError(String(e).includes('no longer available') ? t.conversationText.detailGone : String(e)),
              )
            }
          >
            {t.conversationText.showAll}
          </button>
        </p>
      )}
      {error && <p className={s.error}>{error}</p>}
    </div>
  );
}

function FileChanges({ step }: { step: Activity }) {
  const files = filesOf(step);
  if (!files.length) return <CodeBlock code={step.text} />;
  return (
    <ul className={s.files}>
      {files.map((f) => (
        <FileChange key={f.path} path={f.path} kind={f.kind} />
      ))}
    </ul>
  );
}

function FileChange({ path, kind }: { path: string; kind?: string }) {
  const t = useT();
  const host = useHost();
  const [diff, setDiff] = useState<{ text: string; truncated: boolean } | null>(null);
  const [error, setError] = useState<string | null>(null);
  return (
    <li>
      <button type="button" className={s.fileButton} aria-expanded={!!diff} onClick={() => (diff ? setDiff(null) : host.call<{ text: string; truncated: boolean }>('file_change_diff', { folder: host.folder, file: path }).then(setDiff, (e) => setError(String(e))))}>
        <code>{path}</code>
        {kind && <span className={s.kind}>{kind}</span>}
      </button>
      {diff && <Diff text={diff.text} />}
      {diff?.truncated && <p className={s.truncated}>{t.conversationText.diffTruncated}</p>}
      {error && <p className={s.error}>{error}</p>}
    </li>
  );
}

export function Diff({ text }: { text: string }) {
  return (
    <pre className={s.diff} tabIndex={0}>
      {text.split('\n').map((line, i) => (
        <span key={i} data-line={line.startsWith('+') && !line.startsWith('+++') ? 'add' : line.startsWith('-') && !line.startsWith('---') ? 'remove' : line.startsWith('@@') ? 'hunk' : undefined}>
          {line + '\n'}
        </span>
      ))}
    </pre>
  );
}

function WorkspaceImage({ path }: { path: string }) {
  const host = useHost();
  const [src, setSrc] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    // response_image_data keeps the path inside the project; attachment_image_data would read any
    // absolute path, and image paths come from agent output.
    host.call<string>('response_image_data', { folder: host.folder, href: path }).then(
      (url) => live && url.startsWith('data:image/') && setSrc(url),
      () => {},
    );
    return () => {
      live = false;
    };
  }, [host, path]);
  return src ? <img className={s.image} src={src} alt={path} /> : null;
}
