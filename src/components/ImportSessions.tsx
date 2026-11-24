import { createPortal } from 'react-dom';
import { useEffect, useState } from 'react';
import { call } from '../lib/bridge';
import { useI18n } from '../lib/i18n';

type Group = {
  app: string;
  account: string;
  sessions: number;
  archived: number;
  imported: number;
  projects: number;
};
type Report = { imported: number; updated: number; skipped: number; failed: string[] };

/** Lists the Claude Code and ChatGPT sessions on this computer and imports them in one click. */
export default function ImportSessions({
  onClose,
  onDone,
}: {
  onClose: () => void;
  onDone: () => Promise<void>;
}) {
  const { t } = useI18n();
  const [groups, setGroups] = useState<Group[] | null>(null);
  const [archived, setArchived] = useState(false);
  const [busy, setBusy] = useState(false);
  const [report, setReport] = useState<Report | null>(null);
  const [error, setError] = useState('');
  useEffect(() => {
    call<Group[]>('scan_external_sessions')
      .then(setGroups)
      .catch((e) => setError(String(e)));
  }, []);
  const total = (groups || []).reduce((n, g) => n + g.sessions - (archived ? 0 : g.archived), 0);
  const run = async () => {
    setBusy(true);
    setError('');
    try {
      setReport(await call<Report>('import_external_sessions', { includeArchived: archived }));
      await onDone();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };
  return createPortal(
    <div className="dialog-scrim">
      <div
        className="popup conversation-dialog import-sessions-dialog"
        role="dialog"
        aria-label={t('Import sessions')}
        onKeyDown={(e) => {
          if (e.key === 'Escape' && !busy) onClose();
        }}
      >
        <h2>{t('Import sessions')}</h2>
        <p>
          {t(
            'Claude Code and ChatGPT sessions found on this computer. Their files are only read; projects and folders become Lumen projects.',
          )}
        </p>
        {error && <p role="alert">{error}</p>}
        {!groups && !error && <p>{t('Searching…')}</p>}
        {groups && !groups.length && <p>{t('No sessions found.')}</p>}
        {groups && groups.length > 0 && (
          <table>
            <thead>
              <tr>
                <th>{t('App')}</th>
                <th>{t('Account')}</th>
                <th>{t('Sessions')}</th>
                <th>{t('Projects')}</th>
                <th>{t('Already imported')}</th>
              </tr>
            </thead>
            <tbody>
              {groups.map((g) => (
                <tr key={g.app + g.account}>
                  <td>{g.app}</td>
                  <td>{g.account}</td>
                  <td>
                    {g.sessions - (archived ? 0 : g.archived)}
                    {!archived && g.archived > 0 && (
                      <small>
                        {' '}
                        (+{g.archived} {t('archived')})
                      </small>
                    )}
                  </td>
                  <td>{g.projects}</td>
                  <td>{g.imported}</td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
        <label className="import-archived">
          <input
            type="checkbox"
            checked={archived}
            onChange={(e) => setArchived(e.target.checked)}
          />
          {t('Include archived sessions')}
        </label>
        {report && (
          <p role="status">
            {t('Imported')}: {report.imported} · {t('Updated')}: {report.updated} · {t('Unchanged')}
            : {report.skipped}
            {report.failed.length > 0 && (
              <>
                {' '}
                · {t('Failed')}: {report.failed.join('; ')}
              </>
            )}
          </p>
        )}
        <div className="rename-actions">
          <button type="button" disabled={busy} onClick={onClose}>
            {t(report ? 'Close' : 'Cancel')}
          </button>
          <button type="button" autoFocus disabled={busy || !total} onClick={() => void run()}>
            {busy ? t('Importing…') : `${t('Import all')} (${total})`}
          </button>
        </div>
      </div>
    </div>,
    document.body,
  );
}
