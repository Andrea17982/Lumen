import { useEffect, useState } from 'react';
import { useSyncClient } from '../../sync/react';
import { useT } from '../../i18n';
import s from './Sidebar.module.css';

export type Sample = {
  day: string; account: string; name: string; agent: string; project: string | null;
  reported: number | null; estimate: number | null; quota: number | null; missing: number;
};

export function daily(samples: Sample[]) {
  const sums = new Map<string, Pick<Sample, 'reported' | 'estimate' | 'quota' | 'missing'>>();
  for (const row of samples) {
    const total = sums.get(row.day) ?? { reported: null, estimate: null, quota: null, missing: 0 };
    if (row.reported !== null) total.reported = (total.reported ?? 0) + row.reported;
    if (row.estimate !== null) total.estimate = (total.estimate ?? 0) + row.estimate;
    if (row.quota !== null) total.quota = Math.max(total.quota ?? 0, row.quota);
    total.missing += row.missing;
    sums.set(row.day, total);
  }
  return [...sums];
}

export function UsageHistory() {
  const sync = useSyncClient();
  const t = useT();
  const l = t.usageLog;
  const [open, setOpen] = useState(false);
  const [days, setDays] = useState(7);
  const [data, setData] = useState<Sample[] | null>(null);
  const [error, setError] = useState(false);
  const [filters, setFilters] = useState({ account: '', agent: '', project: '' });
  useEffect(() => {
    if (!open) return;
    let live = true;
    setError(false);
    setData(null);
    setFilters({ account: '', agent: '', project: '' });
    sync.call<Sample[]>('usage_history', { days }).then(
      (rows) => { if (live) setData(rows); },
      () => { if (live) setError(true); },
    );
    return () => { live = false; };
  }, [open, days, sync]);

  const fields = ['account', 'agent', 'project'] as const;
  const rows = daily((data ?? []).filter((row) => fields.every((key) => !filters[key] || filters[key] === row[key])));
  const max = Math.max(1, ...rows.flatMap(([, r]) => [r.reported ?? 0, r.estimate ?? 0]));
  function bar(label: string, value: number | null, percent = false) {
    return <div>{label} {value === null ? '—' : <>
      <meter aria-label={label} value={value} max={percent ? 100 : max} /> {value.toLocaleString()}{percent && '%'}
    </>}</div>;
  }
  return <details className={s.archive} onToggle={(e) => setOpen(e.currentTarget.open)}>
    <summary>{l.title}</summary>
    <select aria-label={l.period} value={days} onChange={(e) => { setDays(Number(e.target.value)); setFilters({ account: '', agent: '', project: '' }); }}>
      {[7, 30, 90].map((n) => <option key={n} value={n}>{n} {l.days}</option>)}
    </select>
    {fields.map((key) => {
      const label = key === 'agent' ? t.archive.agent : l[key];
      const choices = new Map(data?.map((row) => [row[key], key === 'account' ? row.name : row[key]]));
      return <select key={key} aria-label={label} value={filters[key]} onChange={(e) => setFilters({ ...filters, [key]: e.target.value })}>
        <option value="">{label}</option>
        {[...choices].map(([id, name]) => id && <option key={id} value={id}>{name}</option>)}
      </select>;
    })}
    <p>{l.note}</p>
    {error ? <p role="alert">{l.error}</p> : !data ? t.loading : !rows.length ? l.empty : rows.map(([day, r]) =>
      <section key={day}>
        <h3>{day}</h3>
        {bar(l.reported, r.reported)}
        {bar(l.estimated, r.estimate)}
        {!filters.project && bar(l.quota, r.quota, true)}
        <p>{l.missing} {r.missing}</p>
      </section>)}
  </details>;
}
