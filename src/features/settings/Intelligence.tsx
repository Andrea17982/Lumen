import { useEffect, useState } from 'react';
import { Button, ConfirmDialog, Select, Switch } from '../../design/components';
import { daemonText, useLocale, useT } from '../../i18n';
import { formatDate, formatNumber, formatTime, languageTag } from '../../i18n/format';
import { useSyncClient } from '../../sync/react';
import s from './Settings.module.css';

const strategies = ['conservative', 'balanced', 'experimental'] as const;
export type IntelligenceSettings = {
  verifyChanges?: boolean;
  selfHeal?: boolean;
  intelligenceRepair?: boolean;
  intelligence?: boolean;
  intelligenceOnline?: boolean;
  intelligenceApiPricing?: boolean;
  intelligenceLearning?: boolean;
  intelligenceStrategy?: typeof strategies[number];
  intelligenceBenchmarks?: number;
};

export type IntelligenceStatus = {
  feed: { updatedAt: number; benchmarkAt: number; models: number; benchmarks: number; stale: boolean; benchmarkStale: boolean };
  error: string | null;
  history: { at: number; model: string; previous: string; category: string; reason: string }[];
  blocked: string[];
  models: { model: string; runs: number; successes: number; tests: number; input: number | null; output: number | null; coding: number | null }[];
};

export function Intelligence({ value, save }: { value: IntelligenceSettings; save: (change: IntelligenceSettings) => Promise<void> }) {
  const { intelligence: t, verifyChanges } = useT();
  const [open, setOpen] = useState(false);
  const enabled = value.intelligence !== false;
  const online = enabled && value.intelligenceOnline === true;
  return (
    <details className={s.intelligence} onToggle={(e) => setOpen(e.currentTarget.open)}>
      <summary>{t.name}</summary>
      {open && <div className={s.section}>
        <Switch isSelected={enabled} onChange={(intelligence) => void save({ intelligence })}>
          <span className={s.switchText}>{t.enabled}<small>{t.help}</small></span>
        </Switch>
        <Switch isSelected={!!value.verifyChanges} onChange={(checked) => void save({ verifyChanges: checked })}>
          <span className={s.switchText}>{verifyChanges}<small>{t.checkHelp}</small></span>
        </Switch>
        {value.verifyChanges && <Switch isSelected={value.selfHeal !== false} onChange={(selfHeal) => void save({ selfHeal })}>
          <span className={s.switchText}>{t.correct}<small>{t.correctHelp}</small></span>
        </Switch>}
        {enabled && <>
          {value.verifyChanges && value.selfHeal !== false && <Switch isSelected={!!value.intelligenceRepair} onChange={(intelligenceRepair) => void save({ intelligenceRepair })}>
            <span className={s.switchText}>{t.repair}<small>{t.repairHelp}</small></span>
          </Switch>}
          <Switch isSelected={value.intelligenceLearning !== false} onChange={(intelligenceLearning) => void save({ intelligenceLearning })}>
            <span className={s.switchText}>{t.learning}<small>{t.learningHelp}</small></span>
          </Switch>
          <Switch isSelected={online} onChange={(intelligenceOnline) => void save({ intelligenceOnline })}>
            <span className={s.switchText}>{t.online}<small>{t.onlineHelp}</small></span>
          </Switch>
          {online && <Switch isSelected={!!value.intelligenceApiPricing} onChange={(intelligenceApiPricing) => void save({ intelligenceApiPricing })}>
            <span className={s.switchText}>{t.pricing}<small>{t.pricingHelp}</small></span>
          </Switch>}
          <div className={s.fields}>
            <Select label={t.strategy} value={value.intelligenceStrategy ?? 'balanced'}
              options={strategies.map((id) => ({ id, label: t[id] }))}
              onChange={(intelligenceStrategy) => void save({ intelligenceStrategy })} />
            <Select label={t.tests} value={String(value.intelligenceBenchmarks ?? 0)}
              options={Array.from({ length: 11 }, (_, i) => ({ id: String(i), label: i ? String(i) : t.off }))}
              onChange={(limit) => void save({ intelligenceBenchmarks: Number(limit) })} />
          </div>
          <p className={s.help}>{t.testsHelp}</p>
        </>}
        <Results key={String(online)} online={online} />
      </div>}
    </details>
  );
}

function Results({ online }: { online: boolean }) {
  const sync = useSyncClient();
  const t = useT();
  const [data, setData] = useState<IntelligenceStatus | null>(null);
  const [busy, setBusy] = useState(true);
  const [error, setError] = useState('');
  useEffect(() => {
    let live = true;
    sync.call<IntelligenceStatus>('intelligence_status').then(
      (status) => { if (live) setData(status); },
      (e) => { if (live) setError(String(e)); },
    ).finally(() => { if (live) setBusy(false); });
    return () => { live = false; };
  }, [sync]);

  async function run(command?: string, model?: string) {
    setBusy(true);
    setError('');
    try {
      if (command) await sync.call(command, model ? { model } : {});
      setData(await sync.call<IntelligenceStatus>('intelligence_status'));
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  return <>
    <div className={s.actions}>
      <Button isDisabled={busy} onPress={() => void run()}>{t.intelligence.reload}</Button>
      {online && <Button isDisabled={busy} onPress={() => void run('intelligence_refresh')}>{t.intelligence.refresh}</Button>}
      {busy && <span className={s.quiet} role="status">{t.loading}</span>}
    </div>
    {error && <p className={s.error} role="alert">{error}</p>}
    {data && <IntelligenceReport data={data} busy={busy} online={online}
      reset={() => void run('intelligence_reset')} exclude={(model) => void run('intelligence_rollback', model)} />}
  </>;
}

export function IntelligenceReport({ data, busy, online, reset, exclude }: {
  data: IntelligenceStatus; busy: boolean; online: boolean; reset: () => void; exclude: (model: string) => void;
}) {
  const locale = useLocale();
  const catalog = useT();
  const t = catalog.intelligence;
  const { feed, models, history, blocked } = data;
  const date = (ms: number) => formatDate(locale, ms) + ' · ' + formatTime(locale, ms);
  const updated = (at: number, stale: boolean) => at ? date(at) + (stale ? ' · ' + t.stale : '') : t.unavailable;
  const dollars = new Intl.NumberFormat(languageTag(locale), { maximumSignificantDigits: 6 });
  const price = (rate: number | null) => rate == null ? '—' : dollars.format(rate);

  return <>
    {online && <div className={s.quiet}>
      <div>{t.prices} ({feed.models}) · {updated(feed.updatedAt, feed.stale)}</div>
      <div>{t.benchmarks} ({feed.benchmarks}) · {updated(feed.benchmarkAt, feed.benchmarkStale)}</div>
    </div>}
    {data.error && <p className={s.error} role="alert">{daemonText(catalog, data.error)}</p>}
    <details className={s.about}>
      <summary>{t.models} ({models.length})</summary>
      <ul className={s.observations}>
        {models.map((m) => <li key={m.model}>
          <div>
            <strong><bdi>{m.model}</bdi></strong>
            <div className={s.quiet}>{t.outcomes(m.successes, m.runs, m.tests)}</div>
            {m.coding != null && <div className={s.quiet}>{t.coding} · {formatNumber(locale, m.coding)}</div>}
            {(m.input != null || m.output != null) && <div className={s.quiet}>{t.rates(price(m.input), price(m.output))}</div>}
          </div>
        </li>)}
      </ul>
    </details>
    <details className={s.about}>
      <summary>{t.history} ({history.length})</summary>
      <ol className={s.observations}>
        {history.map((item, index) => <li key={item.at + ':' + index}>
          <div>
            <div className={s.quiet}>{date(item.at)}</div>
            <bdi>{item.previous}</bdi> → <strong><bdi>{item.model}</bdi></strong>
            <div className={s.quiet}>{t.categories[item.category] ?? item.category} · {daemonText(catalog, item.reason)}</div>
          </div>
          {!blocked.includes(item.model) && <ConfirmDialog
            trigger={<Button variant="plain" isDisabled={busy} aria-label={t.exclude + ' ' + item.model}>{t.exclude}</Button>}
            title={t.excludeTitle(item.model)} body={t.excludeBody} confirmLabel={t.exclude} cancelLabel={catalog.cancel}
            onConfirm={() => exclude(item.model)} />}
        </li>)}
      </ol>
    </details>
    {blocked.length > 0 && <p className={s.quiet}>{t.blocked} · {blocked.join(', ')}</p>}
    {(models.length + history.length + blocked.length > 0) && <div>
      <ConfirmDialog trigger={<Button variant="plain" isDisabled={busy}>{t.reset}</Button>}
        title={t.resetTitle} body={t.resetBody} confirmLabel={t.reset} cancelLabel={catalog.cancel} danger onConfirm={reset} />
    </div>}
  </>;
}
