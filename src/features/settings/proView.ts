import type { Tone } from '../../design/components';
import type { LicenseProblem, LicenseState, LicenseStatus } from '../../protocol/types';

/** What «Activate Pro» shows for a status. The daemon decides the state; this only picks words. */
export interface ProView {
  tone: Tone;
  /** The catalog key of the sentence under the badge. */
  message: LicenseState | 'offline';
  problem: LicenseProblem | null;
  /** The key field (no licence on this PC) or Check now / Deactivate. */
  canActivate: boolean;
}

const TONE: Record<LicenseState, Tone> = { free: 'neutral', pro: 'success', expired: 'warning', revoked: 'danger', unverifiable: 'warning' };

/** Null while the 1.0 switch is off: nothing about Pro is shown. */
export function proView(status: LicenseStatus | undefined): ProView | null {
  if (!status?.available) return null;
  const offline = status.state === 'pro' && status.offlineUntil !== null;
  return {
    tone: offline ? 'warning' : TONE[status.state],
    message: offline ? 'offline' : status.state,
    problem: status.problem,
    canActivate: status.state === 'free',
  };
}
