import { useEffect, useRef, useState } from 'react';
import { Dialog, Heading, Modal, ModalOverlay } from 'react-aria-components';
import { Button, TextField } from '../../design/components';
import controls from '../../design/components/controls.module.css';
import { daemonText, useT } from '../../i18n';
import { useSyncClient } from '../../sync/react';
import { visibleText } from '../attention/requests';
import s from './Composer.module.css';

type Issue = { reference: string; title: string; body: string; truncated: boolean };
type Props = { onAttach: (files: File[], references: string[]) => Promise<void>; onClose: () => void };
// Each issue carries up to 7,000 characters into a 48 KB attachment budget.
const MAX_ISSUES = 5;
const isLinear = (reference: string) => /^(https:\/\/linear\.app\/|[a-z0-9]+-\d+$)/i.test(reference);

export function IssueImport({ onAttach, onClose }: Props) {
  const t = useT();
  const sync = useSyncClient();
  const [value, setValue] = useState('');
  const [key, setKey] = useState('');
  const [previews, setPreviews] = useState<Issue[]>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const area = useRef<HTMLDivElement>(null);
  const body = useRef<HTMLDivElement>(null);
  const references = [...new Set(value.split(/[\s,]+/).filter(Boolean))];
  const linear = references.some(isLinear);
  const ready = references.length > 0 && references.length <= MAX_ISSUES && (!linear || !!key.trim());

  // The control that had focus is disabled during the request and gone after a preview.
  useEffect(() => {
    if (busy) return;
    if (previews) body.current?.focus();
    else if (error) area.current?.querySelector('textarea')?.focus();
  }, [busy, previews, error]);

  async function submit() {
    if (busy) return;
    setBusy(true);
    setError('');
    try {
      if (previews) {
        const files = previews.map((p) => new File([JSON.stringify(p)], p.reference.replace('/', '-') + '.lumen-issue.json', { type: 'application/json' }));
        await onAttach(files, previews.map((p) => p.reference));
        onClose();
      } else {
        const results = await Promise.allSettled(references.map((reference) =>
          sync.call<Issue>('import_issue', { reference, linearKey: isLinear(reference) ? key : null })));
        // All or nothing: a preview missing one issue would look complete.
        const failed = results.flatMap((r, i) => r.status === 'rejected'
          ? [references.length > 1 ? `${references[i]}: ${daemonText(t, String(r.reason))}` : daemonText(t, String(r.reason))] : []);
        if (failed.length) setError(failed.join(' '));
        else setPreviews(results.flatMap((r) => r.status === 'fulfilled' ? [r.value] : []));
        setKey('');
      }
    } catch (e) {
      setError(daemonText(t, String(e)));
    } finally {
      setBusy(false);
    }
  }

  return (
    <ModalOverlay className={controls.overlay} isOpen isDismissable={!busy} isKeyboardDismissDisabled={busy}
      onOpenChange={(open) => { if (!open) onClose(); }}>
      <Modal className={controls.modal}>
        <Dialog className={controls.dialog}>
          <Heading slot="title">{t.issue.title}</Heading>
          <div className={s.issue} ref={area} onKeyDown={(event) => {
            // Enter previews; Shift+Enter starts the next line of references.
            if (event.key === 'Enter' && !event.shiftKey && (event.target instanceof HTMLTextAreaElement || event.target instanceof HTMLInputElement)) {
              event.preventDefault();
              if (ready) void submit();
            }
          }}>
            {previews ? <>
              {previews.map((p, i) => <div key={p.reference} className={s.issue}>
                <strong><bdi>{p.reference}</bdi> · {visibleText(p.title)}</strong>
                <div className={s.issueBody} ref={i === 0 ? body : undefined} role="region" aria-label={visibleText(p.title)} tabIndex={0}>{visibleText(p.body)}</div>
                {p.truncated && <p>{t.issue.truncated}</p>}
              </div>)}
              <p>{t.issue.previewHelp}</p>
            </> : <>
              <TextField multiline label={t.issue.reference} placeholder="owner/repo#123 · ENG-123" value={value}
                isDisabled={busy} onChange={(v) => { setValue(v); setError(''); }} />
              {references.length > MAX_ISSUES ? <p role="alert">{t.issue.tooMany}</p> : <p>{t.issue.help}</p>}
              {linear && <TextField type="password" autoComplete="off" label={t.issue.key} description={t.issue.keyHelp}
                isDisabled={busy} value={key} onChange={setKey} />}
            </>}
            {error && <p role="alert">{error}</p>}
          </div>
          <div className={controls.dialogActions}>
            <Button isDisabled={busy} onPress={onClose}>{t.cancel}</Button>
            <Button variant="primary" isDisabled={busy || (!previews && !ready)} onPress={() => void submit()}>
              {busy ? t.issue.loading : previews ? t.issue.attach : t.issue.load}
            </Button>
          </div>
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}
