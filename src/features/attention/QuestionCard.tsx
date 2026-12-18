import { useRef, useState } from 'react';
import { Button, Choices, TextField } from '../../design/components';
import { Icon } from '../../design/icons';
import { useT } from '../../i18n';
import type { Answers, Interaction } from '../../protocol/types';
import { collect, complete, visibleText, type QuestionState } from './requests';
import { switchText } from './quota';
import s from './Attention.module.css';

/**
 * Questions the agent asked through its CLI. A secret answer lives only in the field until it is
 * sent: then the field is cleared, and the daemon leaves it out of what it saves.
 */
export function QuestionCard({ request, state, onAnswer, onOpenSignIn }: { request: Interaction; state: QuestionState; onAnswer: (answers: Answers) => Promise<void>; onOpenSignIn: () => Promise<void> }) {
  const t = useT();
  const [chosen, setChosen] = useState<Record<string, string[]>>({});
  const [typed, setTyped] = useState<Record<string, string>>({});
  // A multiple-choice question keeps the free-text field folded away until it is needed.
  const [other, setOther] = useState<Record<string, boolean>>({});
  // The field appears in place of the trigger: focus it, so a keyboard user is not dropped.
  const fields = useRef<Record<string, HTMLDivElement | null>>({});
  const reveal = (id: string) => {
    setOther((x) => ({ ...x, [id]: true }));
    requestAnimationFrame(() => fields.current[id]?.querySelector<HTMLInputElement>('input[type="text"], input[type="password"]')?.focus());
  };
  const [working, setWorking] = useState(false);
  const [sent, setSent] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // A second Enter before React re-renders must not send the answers twice.
  const inFlight = useRef(false);
  const connector = request.kind === 'connector';
  // Lumen's own quota question: worded here from its facts, answered only with its options.
  const quota = request.kind === 'quota-fallback' ? request.quota : undefined;
  // Lumen's own consent before it runs the project's checks: worded here, commands shown as sent.
  const checks = request.kind === 'project-checks' ? (Array.isArray(request.checks) ? request.checks.filter((c) => typeof c === 'string') : []) : undefined;
  const answers = collect(request, chosen, typed);
  const enabled = state === 'open' && !sent && !working;
  const server = connector ? request.questions.find((q) => q.id === request.actionId)?.header : undefined;
  const title = checks ? t.attention.checksTitle : quota ? t.quota.switchTitle : connector ? (server ? t.attention.connector(visibleText(server)) : t.attention.connectorAny) : request.questions.length > 1 ? t.attention.questions : t.attention.question;

  async function submit() {
    if (!enabled || inFlight.current || !complete(request, answers)) return;
    inFlight.current = true;
    setWorking(true);
    setError(null);
    try {
      await onAnswer(answers);
      setSent(true);
    } catch (e) {
      setError(visibleText(String(e)));
    } finally {
      // Typed answers, secret ones included, leave the page once they are sent or refused.
      setTyped({});
      inFlight.current = false;
      setWorking(false);
    }
  }

  return (
    <form
      className={s.card}
      aria-label={title}
      onSubmit={(e) => {
        e.preventDefault();
        void submit();
      }}
    >
      <header className={s.head}>
        <Icon name={connector || checks ? 'shield' : 'info'} />
        <h3>{title}</h3>
      </header>
      {request.worker && <p className={s.meta}>{t.attention.worker(visibleText(request.worker.task))}</p>}
      {connector && <p className={s.meta}>{t.attention.connectorNote}</p>}
      {request.urlOrigin && (
        <p className={s.meta}>
          <code>{visibleText(request.urlOrigin)}</code>{' '}
          <Button variant="plain" isDisabled={!enabled} onPress={() => onOpenSignIn().catch((e) => setError(visibleText(String(e))))}>
            {t.attention.openSignIn}
          </Button>{' '}
          {t.attention.signInHelp}
        </p>
      )}
      {checks && (
        <pre className={s.command} aria-label={t.kinds.command}>
          {checks.map(visibleText).join('\n')}
        </pre>
      )}
      {request.questions.map((q) => {
        const action = connector && q.id === request.actionId;
        const label = quota ? (
          <span>{switchText(t, quota)}</span>
        ) : checks ? (
          <span>{t.attention.checksQuestion}</span>
        ) : (
          <>
            {q.header && !action && <span className={s.header}>{visibleText(q.header)} </span>}
            <span>{visibleText(action ? q.question.split('\n').slice(1).join('\n') || q.question : q.question)}</span>
            {q.optional && <span className={s.optional}> {t.attention.optional}</span>}
          </>
        );
        const optionLabel = (option: string) =>
          checks && Object.hasOwn(t.attention.checksOptions, option)
            ? t.attention.checksOptions[option]
            : quota && Object.hasOwn(t.quota.options, option) ? t.quota.options[option] : action && Object.hasOwn(t.attention.actions, option) ? t.attention.actions[option] : visibleText(option);
        const optionHelp = (option: string, description: string) =>
          checks && Object.hasOwn(t.attention.checksHelp, option)
            ? t.attention.checksHelp[option]
            : quota && Object.hasOwn(t.quota.optionHelp, option) ? t.quota.optionHelp[option] : description ? visibleText(description) : undefined;
        return (
          <div key={q.id} className={s.question} ref={(el) => { fields.current[q.id] = el; }}>
            {q.options.length > 0 ? (
              <Choices
                label={label}
                multiple={q.multiSelect}
                isDisabled={!enabled}
                value={chosen[q.id] ?? []}
                choices={q.options.map((o) => ({ id: o.label, label: optionLabel(o.label), description: optionHelp(o.label, o.description) }))}
                onChange={(v) => {
                  setChosen((c) => ({ ...c, [q.id]: v }));
                  // One answer: choosing an option replaces a typed one.
                  if (!q.multiSelect) setTyped((x) => ({ ...x, [q.id]: '' }));
                }}
              />
            ) : (
              <p className={s.questionText}>{label}</p>
            )}
            {!action && !quota && !checks && (q.options.length === 0 || q.secret || other[q.id] ? (
              <TextField
                label={q.secret ? t.attention.secretAnswer : t.attention.yourAnswer}
                type={q.secret ? 'password' : 'text'}
                autoComplete="off"
                value={typed[q.id] ?? ''}
                isDisabled={!enabled}
                onChange={(v) => {
                  setTyped((x) => ({ ...x, [q.id]: v }));
                  if (!q.multiSelect && v) setChosen((c) => ({ ...c, [q.id]: [] }));
                }}
              />
            ) : (
              <Button variant="plain" isDisabled={!enabled} onPress={() => reveal(q.id)}>
                {t.attention.otherAnswer}
              </Button>
            ))}
          </div>
        );
      })}
      <div className={s.actions}>
        {state === 'unknown' && !sent && <span className={s.status}>{t.attention.unknown}</span>}
        {sent ? (
          <span className={s.status} role="status">
            {t.attention.sent}
          </span>
        ) : (
          <Button variant="primary" type="submit" isDisabled={!enabled || !complete(request, answers)}>
            {t.attention.sendAnswers}
          </Button>
        )}
      </div>
      {error && (
        <p className={s.error} role="alert">
          {error}
        </p>
      )}
    </form>
  );
}
