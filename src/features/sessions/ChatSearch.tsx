import { useEffect, useState } from 'react';
import { Button, SearchField } from '../../design/components';
import { useT } from '../../i18n';
import { useSyncClient } from '../../sync/react';
import s from './Sidebar.module.css';

type Hit = { session: string; message: string; project: string; title: string; snippet: string };

export function dates(from: string, to: string) {
  const end = new Date(to + 'T00:00');
  end.setDate(end.getDate() + 1);
  return { since: from ? +new Date(from + 'T00:00') : 0, until: to ? +end : Number.MAX_SAFE_INTEGER };
}

export function ChatSearch({ onSelect, selected }: { onSelect: (id: string) => void; selected: string | null }) {
  const t = useT();
  const sync = useSyncClient();
  const [query, setQuery] = useState('');
  const [agent, setAgent] = useState('');
  const [from, setFrom] = useState('');
  const [to, setTo] = useState('');
  const [offset, setOffset] = useState(0);
  const [hits, setHits] = useState<Hit[]>([]);
  const [failed, setFailed] = useState(false);
  const [loading, setLoading] = useState(false);
  const [missing, setMissing] = useState(false);
  const [target, setTarget] = useState<Hit | null>(null);
  useEffect(() => {
    if (!target) return;
    if (target.session !== selected) return setTarget(null);
    const observer = new MutationObserver(jump);
    function jump() {
      const node = document.getElementById('message-' + target?.message);
      if (!node) return;
      observer.disconnect();
      node.tabIndex = -1;
      node.focus({ preventScroll: true });
      node.scrollIntoView({ block: 'center' });
      setTarget(null);
    }
    observer.observe(document.querySelector('main') ?? document.body, { childList: true, subtree: true });
    jump();
    const timeout = setTimeout(() => { setTarget(null); setMissing(true); }, 60000);
    return () => { observer.disconnect(); clearTimeout(timeout); };
  }, [target, selected]);

  useEffect(() => {
    let live = true;
    setFailed(false);
    setMissing(false);
    setLoading(!!query.trim());
    if (!offset) setHits([]);
    if (!query.trim()) return;
    const timer = setTimeout(() => {
      sync.call<Hit[]>('search_chats', { query, agent, ...dates(from, to), offset }).then(
        (page) => { if (live) setHits((old) => old.slice(0, offset).concat(page)); },
        () => { if (live) setFailed(true); },
      ).finally(() => { if (live) setLoading(false); });
    }, 250);
    return () => { live = false; clearTimeout(timer); };
  }, [sync, query, agent, from, to, offset]);

  return <details className={s.archive}>
    <summary>{t.archive.title}</summary>
    <SearchField label={t.archive.title} clearLabel={t.clearSearch} value={query} onChange={(v) => { setQuery(v); setOffset(0); }} />
    <select aria-label={t.archive.agent} value={agent} onChange={(e) => { setAgent(e.target.value); setOffset(0); }}>
      <option value="">{t.archive.agent}</option>
      {['claude','codex','agy','opencode','ollama','cursor-agent','droid','unleashed-api','openai-api','anthropic-api','google-api'].map((a) => <option key={a}>{a}</option>)}
    </select>
    <label>{t.archive.from} <input type="date" value={from} onChange={(e) => { setFrom(e.target.value); setOffset(0); }} /></label>
    <label>{t.archive.to} <input type="date" value={to} onChange={(e) => { setTo(e.target.value); setOffset(0); }} /></label>
    {missing && <p role="alert">{t.archive.missing}</p>}
    {failed ? <p role="alert">{t.archive.failed}</p> : <span aria-live="polite">{loading ? t.loading : query.trim() && !hits.length ? t.sidebar.noResults : ''}</span>}
    {hits.slice(0, offset + 20).map((hit) => <button key={hit.message} onClick={() => { setTarget(hit); onSelect(hit.session); }}>
      <strong>{hit.title || t.untitled}</strong> · {hit.project}<br />{hit.snippet}
    </button>)}
    {hits.length > offset + 20 && <Button variant="plain" onPress={() => setOffset(offset + 20)}>{t.sidebar.showMore}</Button>}
  </details>;
}
