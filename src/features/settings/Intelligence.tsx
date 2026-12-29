import { useState } from 'react';
import { Button, ConfirmDialog, Switch } from '../../design/components';
import { useT } from '../../i18n';
import { useSyncClient } from '../../sync/react';
import s from './Settings.module.css';

export type IntelligenceSettings = {
  verifyChanges?: boolean;
  intelligence?: boolean;
};

/** Two choices; strategy, sources, tests and escalation are Lumen's own (`settings.rs`). */
export function Intelligence({ value, save }: { value: IntelligenceSettings; save: (change: IntelligenceSettings) => Promise<void> }) {
  const catalog = useT();
  const t = catalog.intelligence;
  const sync = useSyncClient();
  const [error, setError] = useState('');
  return (
    <>
      <Switch isSelected={value.intelligence !== false} onChange={(intelligence) => void save({ intelligence })}>
        <span className={s.switchText}>{t.name}<small>{t.help}</small></span>
      </Switch>
      <Switch isSelected={!!value.verifyChanges} onChange={(verifyChanges) => void save({ verifyChanges })}>
        <span className={s.switchText}>{catalog.verifyChanges}<small>{t.checkHelp}</small></span>
      </Switch>
      <div>
        <ConfirmDialog trigger={<Button variant="plain">{t.reset}</Button>} title={t.resetTitle} body={t.resetBody} confirmLabel={t.reset} cancelLabel={catalog.cancel} danger
          onConfirm={() => {
            setError('');
            void sync.call('intelligence_reset').catch((e) => setError(String(e)));
          }} />
      </div>
      {error && <p className={s.error} role="alert">{error}</p>}
    </>
  );
}
