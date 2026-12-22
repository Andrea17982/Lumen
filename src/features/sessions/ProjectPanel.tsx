import { useEffect, useState } from 'react';
import { Button, IconButton, TextField } from '../../design/components';
import { daemonText, useT } from '../../i18n';
import type { Session } from '../../protocol/types';
import { useSyncClient } from '../../sync/react';
import { Checks, Routines } from './ProjectExtras';
import s from './ProjectPanel.module.css';

export function ProjectPanel({ session, folder, routines, onClose }: { session: Session; folder: string; routines: boolean; onClose: () => void }) {
  const t = useT();
  const title = routines ? t.routines.title : t.project.open;
  return (
    <aside className={s.panel} aria-label={title}>
      <header className={s.head}>
        <h2>{title}</h2>
        <IconButton icon="close" label={t.project.close} onPress={onClose} />
      </header>
      {routines ? <Routines session={session} /> : <><Notes key={folder} folder={folder} /><Checks folder={folder} /></>}
    </aside>
  );
}

function Notes({ folder }: { folder: string }) {
  const t = useT();
  const sync = useSyncClient();
  const [notes, setNotes] = useState<string | null>(null);
  const [saved, setSaved] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [scope, setScope] = useState('');
  const [path, setPath] = useState('');
  const [busy, setBusy] = useState(false);
  const [reload, setReload] = useState(0);
  const target = path.trim().replaceAll('\\', '/').replace(/\/+$/, '');
  // After an error the same folder can be opened again.
  const canLoad = !busy && notes === saved && (target !== scope || error !== null);

  useEffect(() => {
    let live = true;
    setNotes(null);
    setSaved(null);
    setError(null);
    sync.call<string>('load_project_notes', { folder, scope }).then((notes) => {
      if (!live) return;
      setNotes(notes);
      setSaved(notes);
    }, (e) => { if (live) setError(String(e)); });
    return () => { live = false; };
  }, [sync, folder, scope, reload]);

  return (
    <section className={s.section}>
      <form className={s.section} onSubmit={(event) => {
        event.preventDefault();
        if (!canLoad) return;
        setScope(target);
        setReload((n) => n + 1);
      }}>
      <TextField label={t.project.scope} placeholder="src/ui" value={path} onChange={setPath} isDisabled={busy || notes !== saved} />
      <div className={s.actions}>
        <Button type="submit" isDisabled={!canLoad}>{t.project.load}</Button>
      </div>
      </form>
      <label className={s.label} htmlFor="project-notes">{t.project.notes}</label>
      <code className={s.help}>{scope && scope + '/'}LUMEN.md</code>
      <p className={s.help}>{t.project.notesHelp}</p>
      <textarea id="project-notes" className={s.notes} value={notes ?? ''} disabled={notes === null || busy || target !== scope} onChange={(e) => setNotes(e.target.value)} rows={8} />
      <div className={s.actions}>
        {saved !== null && notes === saved && notes !== '' && <span className={s.help}>{t.project.saved}</span>}
        {notes !== saved && <Button isDisabled={busy} onPress={() => setNotes(saved)}>{t.cancel}</Button>}
        <Button variant="secondary" isDisabled={busy || notes === null || notes === saved || target !== scope} onPress={() => {
          setError(null);
          setBusy(true);
          sync.call('save_project_context', { folder, scope, notes }).then(() => setSaved(notes), (e) => setError(String(e))).finally(() => setBusy(false));
        }}>
          {t.project.save}
        </Button>
      </div>
      {error && <p className={s.error} role="alert">{daemonText(t, error)}</p>}
    </section>
  );
}
