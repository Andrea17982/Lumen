import { useRef, useState } from 'react';
import { Button } from '../../design/components';
import { Icon } from '../../design/icons';
import { daemonText, useT } from '../../i18n';
import type { Answers, AutoChoice, Interaction } from '../../protocol/types';
import { autoChoiceLabel } from './quota';
import { visibleText, type QuestionState } from './requests';
import s from './Attention.module.css';

/** The answer that keeps Auto's choice. */
export const USE_AUTO_CHOICE: Answers = { choice: ['Use'], route: [] };

/** The answer that runs the request on the model the user picked instead. */
export function chooseAnother(route: { accountId: string; model: string; effort: string }): Answers {
  return { choice: ['Choose another'], route: [JSON.stringify(route)] };
}

/**
 * Auto's model and reasoning for a request, before anything is sent: the user keeps it or picks
 * another model in the composer, as after a quota stop. The daemon checks the pick and learns.
 */
export function AutoChoiceCard({ request, choice, state, onAnswer, onChoose }: { request: Interaction; choice: AutoChoice; state: QuestionState; onAnswer: (answers: Answers) => Promise<void>; onChoose?: (requestId: string) => void }) {
  const t = useT();
  const [working, setWorking] = useState(false);
  const [sent, setSent] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // A second press before React re-renders must not answer twice.
  const inFlight = useRef(false);
  const enabled = state === 'open' && !sent && !working;

  async function use() {
    if (!enabled || inFlight.current) return;
    inFlight.current = true;
    setWorking(true);
    setError(null);
    try {
      await onAnswer(USE_AUTO_CHOICE);
      setSent(true);
    } catch (e) {
      setError(visibleText(String(e)));
    } finally {
      inFlight.current = false;
      setWorking(false);
    }
  }

  return (
    <section className={s.card} aria-label={t.autoChoice.title}>
      <header className={s.head}>
        <Icon name="info" />
        <h3>{t.autoChoice.title}</h3>
      </header>
      <p className={s.reason}>
        {t.autoChoice.choice(autoChoiceLabel(t, choice), visibleText(choice.account))} {t.autoChoice.question}
      </p>
      {choice.intelligence && <p className={s.meta}>{t.intelligence.name} · {daemonText(t, choice.intelligence)}</p>}
      {choice.personalized && <p className={s.meta}>{t.autoChoice.personalized}</p>}
      {choice.weaker && <p className={s.meta}>{t.quota.switchWeaker}</p>}
      {choice.problem && (
        <p className={s.error} role="alert">
          {visibleText(choice.problem)}
        </p>
      )}
      <div className={s.actions}>
        {state === 'unknown' && !sent && <span className={s.status}>{t.attention.unknown}</span>}
        {sent ? (
          <span className={s.status} role="status">
            {t.attention.sent}
          </span>
        ) : (
          <>
            <Button variant="primary" isDisabled={!enabled} onPress={() => void use()}>
              {t.autoChoice.use}
            </Button>
            {onChoose && (
              <Button variant="secondary" isDisabled={!enabled} onPress={() => onChoose(request.id)}>
                {t.autoChoice.another}
              </Button>
            )}
          </>
        )}
      </div>
      {error && (
        <p className={s.error} role="alert">
          {error}
        </p>
      )}
    </section>
  );
}
