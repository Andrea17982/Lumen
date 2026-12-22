import { useEffect, useRef, useState } from 'react';
import { Dialog, Heading, Modal, ModalOverlay } from 'react-aria-components';
import { Button, IconButton, TextField } from '../../design/components';
import controls from '../../design/components/controls.module.css';
import { daemonText, useT } from '../../i18n';
import { useSyncClient } from '../../sync/react';
import { visibleText } from '../attention/requests';
import s from './Composer.module.css';

type Issue = { reference: string; title: string; body: string; truncated: boolean };
type Props = { disabled: boolean; onAttach: (file: File, reference: string) => Promise<void> };

export function IssueImport({ disabled, onAttach }: Props) {
  const [open, setOpen] = useState(false);
  const t = useT();
  return <>
    <IconButton icon="ticket" label={t.issue.title} isDisabled={disabled} onPress={() => setOpen(true)} />
    {open && <ImportDialog onAttach={onAttach} close={() => setOpen(false)} />}
  </>;
}

function ImportDialog({ onAttach, close }: Pick<Props, 'onAttach'> & { close: () => void }) {
  const t = useT();
  const sync = useSyncClient();
  const [reference, setReference] = useState('');
  const [key, setKey] = useState('');
  const [preview, setPreview] = useState<Issue>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const area = useRef<HTMLDivElement>(null);
  const body = useRef<HTMLDivElement>(null);
  const linear = /^(https:\/\/linear\.app\/|[a-z0-9]+-\d+$)/i.test(reference.trim());

  // The control that had focus is disabled during the request and gone after a preview.
  useEffect(() => {
    if (busy) return;
    if (preview) body.current?.focus();
    else if (error) area.current?.querySelector('input')?.focus();
  }, [busy, preview, error]);

  async function submit() {
    if (busy) return;
    setBusy(true);
    setError('');
    try {
      if (preview) {
        const name = preview.reference.replace('/', '-') + '.lumen-issue.json';
        await onAttach(new File([JSON.stringify(preview)], name, { type: 'application/json' }), preview.reference);
        close();
      } else {
        const issue = await sync.call<Issue>('import_issue', { reference, linearKey: linear ? key : null });
        setPreview(issue);
      }
    } catch (e) {
      setError(daemonText(t, String(e)));
    } finally {
      setKey('');
      setBusy(false);
    }
  }

  return (
    <ModalOverlay className={controls.overlay} isOpen isDismissable={!busy} isKeyboardDismissDisabled={busy}
      onOpenChange={(open) => { if (!open) close(); }}>
      <Modal className={controls.modal}>
        <Dialog className={controls.dialog}>
          <Heading slot="title">{t.issue.title}</Heading>
          <div className={s.issue} ref={area} onKeyDown={(event) => {
            if (event.key === 'Enter' && event.target instanceof HTMLInputElement) {
              event.preventDefault();
              if (reference.trim() && (!linear || key.trim())) void submit();
            }
          }}>
            {preview ? <>
              <strong><bdi>{preview.reference}</bdi> · {visibleText(preview.title)}</strong>
              <div className={s.issueBody} ref={body} role="region" aria-label={visibleText(preview.title)} tabIndex={0}>{visibleText(preview.body)}</div>
              {preview.truncated && <p>{t.issue.truncated}</p>}
              <p>{t.issue.previewHelp}</p>
            </> : <>
              <TextField label={t.issue.reference} placeholder="owner/repo#123 · ENG-123" value={reference}
                isDisabled={busy} onChange={(v) => { setReference(v); setKey(''); setError(''); }} />
              {linear ? <TextField type="password" autoComplete="off" label={t.issue.key} description={t.issue.keyHelp}
                isDisabled={busy} value={key} onChange={setKey} /> : <p>{t.issue.help}</p>}
            </>}
            {error && <p role="alert">{error}</p>}
          </div>
          <div className={controls.dialogActions}>
            <Button isDisabled={busy} onPress={close}>{t.cancel}</Button>
            <Button variant="primary" isDisabled={busy || !reference.trim() || (!preview && linear && !key.trim())} onPress={() => void submit()}>
              {busy ? t.issue.loading : preview ? t.issue.attach : t.issue.load}
            </Button>
          </div>
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}
