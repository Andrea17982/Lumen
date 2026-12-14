import { useEffect, useState } from 'react';
import { Button, Select, TextField } from '../../design/components';
import { useT } from '../../i18n';
import { useSyncClient, useSyncState } from '../../sync/react';
import s from './Settings.module.css';

type Scope = { project: string; account: string };
type State = { running: boolean; authority?: string; inviting?: Scope; pending?: string; devices?: (Scope & {id: string})[] };
type Entry = { at: number; device: string; action: string; result: string };

export function Remote() {
  const sync = useSyncClient();
  const t = useT().remote;
  const projects = useSyncState(st => st.workspaces);
  const accounts = useSyncState(st => st.accounts).filter(a => a.provider === 'claude' || a.provider === 'gpt');
  const [state, set] = useState<State>();
  const [config, configure] = useState({ip:'', host:'', port:'8443', cert:'', key:''});
  const [project, selectProject] = useState('');
  const [account, selectAccount] = useState('');
  const [qr, show] = useState('');
  const [busy, wait] = useState(false);
  const [offline, disconnected] = useState(false);
  const [error, fail] = useState(false);
  const [entries, log] = useState<Entry[]>([]);
  useEffect(() => {
    if (busy) return;
    let live = true;
    let timer: ReturnType<typeof setTimeout>;
    const poll = async () => {
      try {
        const next = await sync.call<State>('remote_status', {});
        if (!live) return;
        disconnected(false);
        set(next);
        if (!next.inviting || next.pending) show('');
        if (next.running) timer = setTimeout(poll, 2000);
      } catch { if (live) { disconnected(true); show(''); timer = setTimeout(poll, 3000); } }
    };
    void poll();
    return () => { live = false; clearTimeout(timer); };
  }, [sync,busy]);
  async function run(name: string, args: Record<string,unknown> = {}) {
    wait(true); fail(false);
    try {
      if (name === 'invite') show((await sync.call<{qr:string}>('remote_invite',args)).qr);
      else if (name === 'log') log(await sync.call<Entry[]>('remote_log',{}));
      else { await sync.call('remote_' + name,args); show(''); }
    } catch { fail(true); }
    finally { wait(false); }
  }
  const scope = (item: Scope) => [projects.find(p=>p.id===item.project)?.name, accounts.find(a=>a.id===item.account)?.name].join(' · ');
  return <section aria-label={t.title} className={s.card}>
    <h3>{t.title}</h3>
    <p className={s.help}>{t.explain}</p>
    {(error || offline) && <p role="alert">{t.failed}</p>}
    {state && !offline && (!state.running ? <>
      <p className={s.help}>{t.tls}</p>
      {(['ip','host','port','cert','key'] as const).map(field => <TextField key={field} label={t[field]} value={config[field]} onChange={v=>configure({...config,[field]:v})} />)}
      <Button variant="primary" isDisabled={busy || !Object.values(config).every(Boolean)} onPress={()=>void run('start',{...config,port:Number(config.port)})}>{t.start}</Button>
    </> : <>
      <div className={s.row}><strong>{state.authority}</strong><Button isDisabled={busy} onPress={()=>void run('stop')}>{t.stop}</Button></div>
      {!state.inviting ? <>
        <Select label={t.project} value={project} options={projects.map(w=>({id:w.id,label:w.name}))} onChange={selectProject}/>
        <Select label={t.account} value={account} options={accounts.map(a=>({id:a.id,label:a.name}))} onChange={selectAccount}/>
        <Button isDisabled={busy || !project || !account} onPress={()=>void run('invite',{project,account})}>{t.pair}</Button>
      </> : <>
        <p>{scope(state.inviting)}</p>
        {qr && <img width="220" height="220" alt={t.scan} src={'data:image/svg+xml;base64,'+qr}/>}
        {state.pending && <><p role="status">{t.match} <strong>{state.pending}</strong></p><Button isDisabled={busy} onPress={()=>void run('confirm',{code:state.pending})}>{t.confirm}</Button></>}
        <Button isDisabled={busy} onPress={()=>void run('reject')}>{t.cancel}</Button>
      </>}
      {state.devices?.map(d=><div key={d.id} className={s.row}><span>{d.id} · {scope(d)}</span><Button isDisabled={busy} onPress={()=>void run('revoke',{id:d.id})}>{t.revoke}</Button></div>)}
    </>)}
    <Button variant="plain" isDisabled={busy} onPress={()=>void run('log')}>{t.log}</Button>
    {entries.map((e,i)=><p className={s.quiet} key={i}>{new Date(e.at).toLocaleString()} · {e.device} · {e.action} · {e.result}</p>)}
  </section>;
}
