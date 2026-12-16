import { useEffect, useRef, useState } from 'react';
import { Badge, Button, ConfirmDialog, TextField } from '../../design/components';
import { formatDate, formatTime } from '../../i18n/format';
import { useLocale, useT } from '../../i18n';
import { useSyncClient, useSyncState } from '../../sync/react';
import { proView } from './proView';
import s from './Settings.module.css';
import { Remote } from './Remote';

type Busy = 'activate' | 'check' | 'deactivate' | 'purchase' | null;

/**
 * Activate Pro: one key, its status, and the way to move it to another PC. The daemon decides
 * the status; this screen shows what its `lumen:license` event says (every licence command
 * announces before it answers), so a reply and a later check can never overwrite each other.
 */
export function Pro() {
  const t = useT();
  const locale = useLocale();
  const sync = useSyncClient();
  const license = useSyncState((st) => st.license);
  const [key, setKey] = useState('');
  const [busy, setBusy] = useState<Busy>(null);
  const [error, setError] = useState<string | null>(null);
  const [dialog, setDialog] = useState<'deactivate' | 'remove' | null>(null);
  // Deactivate failed: Remove from this PC becomes the way out.
  const [stuck, setStuck] = useState(false);
  // A new status (from this screen, the daily check or another window) clears what an earlier
  // command left on screen.
  const seen = `${license?.state}|${license?.keyHint}|${license?.checkedAt}`;
  const [shown, setShown] = useState(seen);
  if (shown !== seen) {
    setShown(seen);
    setError(null);
    if (license?.state === 'free' || license?.state === 'pro') setStuck(false);
  }
  const view = proView(license);
  // The key field, or Check now and Deactivate.
  const controls = useRef<HTMLDivElement>(null);
  const canActivate = view?.canActivate;
  // The control the user pressed disappears when the status flips: keep the focus on screen,
  // once the command has finished (its controls are disabled until then).
  const shownControls = useRef(canActivate);
  useEffect(() => {
    if (shownControls.current === canActivate || busy !== null) return;
    shownControls.current = canActivate;
    controls.current?.querySelector<HTMLElement>('input, button')?.focus();
  }, [canActivate, busy]);
  if (!license || !view) return null;
  const p = t.pro;
  const date = (ms: number) => formatDate(locale, ms);
  const run = (command: string, args: Record<string, unknown>, kind: NonNullable<Busy>, done?: () => void) => {
    setError(null);
    setBusy(kind);
    sync
      .call(command, args)
      .then(done, (e) => {
        setError(String(e));
        if (kind === 'deactivate') setStuck(true);
      })
      .finally(() => setBusy(null));
  };
  const message = view.message === 'offline' ? p.explain.offline(date(license.offlineUntil ?? 0)) : p.explain[view.message];
  // Buying is offered only when there is nothing to keep using: never on an active Pro (or
  // unverifiable key, where Check now is the answer).
  const canBuy =
    license.purchaseUrl !== null && (license.state === 'free' || license.state === 'expired' || license.state === 'revoked');
  return (
    <div className={s.section}>
      <div className={s.api}>
        <p className={s.help}>{p.intro}</p>
        <div className={s.row}>
          <Badge tone={view.tone}>{p.states[view.message]}</Badge>
          {license.keyHint && <span className={s.quiet}>{p.key(license.keyHint)}</span>}
        </div>
        <p className={s.quiet} role="status">
          {message}
        </p>
        {view.problem && <p className={s.help}>{p.problems[view.problem]}</p>}
        {license.state === 'pro' && license.expiresAt !== null && <p className={s.quiet}>{p.until(date(license.expiresAt))}</p>}
        {license.checkedAt !== null && <p className={s.quiet}>{p.checked(`${date(license.checkedAt)} ${formatTime(locale, license.checkedAt)}`)}</p>}
        {error && (
          <p className={s.error} role="alert">
            {error}
          </p>
        )}
        {!license.purchaseUrl && license.state === 'free' && <p className={s.help}>{p.notOnSale}</p>}
        {canBuy && (
          <div className={s.actions}>
            <Button
              variant="primary"
              isDisabled={busy !== null}
              onPress={() => run('license_open_purchase', {}, 'purchase')}
            >
              {busy === 'purchase' ? p.opening : p.buy}
            </Button>
          </div>
        )}
        <div ref={controls}>
        {view.canActivate ? (
          <form
            className={s.row}
            onSubmit={(e) => {
              e.preventDefault();
              // Kept after a failure, so a typo or a lost connection needs no second paste.
              run('license_activate', { key }, 'activate', () => setKey(''));
            }}
          >
            <TextField label={p.keyLabel} type="password" autoComplete="off" value={key} onChange={setKey} description={p.keyHelp} />
            <Button variant="primary" type="submit" isDisabled={!key.trim() || busy !== null}>
              {busy === 'activate' ? p.activating : p.activate}
            </Button>
          </form>
        ) : (
          <div className={s.actions}>
            <Button variant="secondary" isDisabled={busy !== null} onPress={() => run('license_refresh', {}, 'check')}>
              {busy === 'check' ? p.checking : p.check}
            </Button>
            <Button variant="secondary" isDisabled={busy !== null} onPress={() => setDialog('deactivate')}>
              {busy === 'deactivate' ? p.deactivating : p.deactivate}
            </Button>
            {stuck && (
              <Button variant="danger" isDisabled={busy !== null} onPress={() => setDialog('remove')}>
                {p.remove}
              </Button>
            )}
          </div>
        )}
        </div>
      </div>
      {license.active && <Remote />}
      <ConfirmDialog
        isOpen={dialog !== null}
        onOpenChange={(open) => !open && setDialog(null)}
        title={dialog === 'remove' ? p.removeTitle : p.deactivateTitle}
        body={dialog === 'remove' ? p.removeBody : p.deactivateBody}
        confirmLabel={dialog === 'remove' ? p.remove : p.deactivate}
        cancelLabel={t.cancel}
        danger={dialog === 'remove'}
        onConfirm={() => run('license_deactivate', { force: dialog === 'remove' }, 'deactivate')}
      />
    </div>
  );
}
