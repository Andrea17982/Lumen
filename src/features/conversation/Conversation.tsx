import { useEffect, useMemo, useRef, useState } from 'react';
import { useT } from '../../i18n';
import { isSessionActive, type Session } from '../../protocol/types';
import { useSyncClient, useSyncState } from '../../sync/react';
import { Attention } from '../attention/Attention';
import { Composer } from '../composer/Composer';
import { MarkdownHostContext, type MarkdownHost } from './Markdown';
import { ConversationContext, type ConversationHost } from './MessageView';
import { RewindContext, useRewind, type RewindHost } from './Rewind';
import { Transcript } from './Transcript';
import { visibleText } from '../attention/requests';
import s from './Conversation.module.css';


/** A session: its transcript, the user's messages on their way, and the composer. */
export function Conversation({ session, importing, onImportDone }: { session: Session; importing?: boolean; onImportDone?: () => void }) {
  const t = useT();
  const sync = useSyncClient();
  const transcript = useSyncState((st) => st.transcripts[session.id]);
  const allOutgoing = useSyncState((st) => st.outgoing);
  const outgoing = useMemo(() => allOutgoing.filter((o) => o.sessionId === session.id), [allOutgoing, session.id]);
  const running = isSessionActive(session.status);
  const connected = useSyncState((st) => st.connection.state === 'connected');
  // A rewind gives the original prompt back to the composer, to edit and send again.
  const [draft, setDraft] = useState<{ text: string } | null>(null);
  const [handoff, setHandoff] = useState<string>();
  const continuation = transcript?.messages.at(-1)?.id === handoff && !running ? handoff : undefined;
  // Another model for Auto's choice: offered only while that question still waits.
  const [picking, setPicking] = useState<string>();
  const pending = useSyncState((st) => st.questions);
  const pick = picking && pending?.includes(picking) ? picking : undefined;
  const [linkError, setLinkError] = useState<string | null>(null);
  const rewind = useRewind(session.id, (command, args) => sync.call(command, args), (prompt) => {
    setDraft({ text: prompt });
    void sync.resync();
  });
  const rewindHost = useMemo<RewindHost>(() => ({ enabled: connected && !running, start: rewind.start }), [connected, running, rewind.start]);

  const host = useMemo<ConversationHost>(() => ({ sessionId: session.id, folder: session.workspace, call: (command, args) => sync.call(command, args) }), [sync, session.id, session.workspace]);
  const links = useMemo<MarkdownHost>(
    () => ({
      // The daemon validates the target and the shell opens it; nothing opens from the page.
      openLink: (href) => {
        setLinkError(null);
        void sync.call('open_response_link', { folder: session.workspace, href }).catch((error) => setLinkError(visibleText(String(error))));
      },
      image: (href) => sync.call<string>('response_image_data', { folder: session.workspace, href }),
    }),
    [sync, session.workspace],
  );

  return (
    <ConversationContext value={host}>
      <RewindContext value={rewindHost}>
      <MarkdownHostContext value={links}>
        <Announcer status={session.status} />
        {!transcript ? (
          <p className={s.placeholder}>{t.loading}</p>
        ) : transcript.messages.length === 0 && outgoing.length === 0 ? (
          <p className={s.placeholder}>{t.emptyTranscript}</p>
        ) : (
          <Transcript messages={transcript.messages} running={running} outgoing={outgoing} onDismiss={(id) => sync.dismiss(id)} />
        )}
        {rewind.dialog}
        {linkError && <p className={s.error} role="alert">{linkError}</p>}
        <Attention session={session} choosing={!!continuation || !!pick} onChoose={setHandoff} onPick={setPicking} />
        <Composer session={session} draft={draft} continuation={continuation} onContinuationDone={() => setHandoff(undefined)} pick={pick} onPickDone={() => setPicking(undefined)} importing={importing} onImportDone={onImportDone} />
      </MarkdownHostContext>
      </RewindContext>
    </ConversationContext>
  );
}

/** Says when a turn starts, ends or fails: politely, and never once per streamed token. */
function Announcer({ status }: { status: string }) {
  const t = useT();
  const previous = useRef(status);
  const [message, setMessage] = useState('');
  useEffect(() => {
    const was = previous.current;
    previous.current = status;
    if (was === status) return;
    if (isSessionActive(status) && !isSessionActive(was)) setMessage(t.conversationText.replying);
    else if (!isSessionActive(status) && isSessionActive(was)) setMessage(t.status[status] ?? status);
  }, [status, t]);
  return (
    <div className={s.announcer} aria-live="polite">
      {message}
    </div>
  );
}
