import { describe, expect, it } from 'vitest';
import type { LicenseStatus } from '../../protocol/types';
import { catalogs } from '../../i18n';
import { proView } from './proView';

const status = (over: Partial<LicenseStatus>): LicenseStatus => ({ available: true, state: 'free', active: false, keyHint: null, expiresAt: null, verifiedAt: null, checkedAt: null, offlineUntil: null, problem: null, purchaseUrl: null, ...over });

describe('proView', () => {
  it('shows nothing while the 1.0 switch is off or the daemon has no licence', () => {
    expect(proView(undefined)).toBeNull();
    expect(proView(status({ available: false, state: 'pro', active: false }))).toBeNull();
  });

  it('asks for a key only when this PC has none', () => {
    expect(proView(status({}))).toMatchObject({ tone: 'neutral', message: 'free', canActivate: true });
    for (const state of ['pro', 'expired', 'revoked', 'unverifiable'] as const) {
      expect(proView(status({ state, keyHint: '04DA' }))?.canActivate).toBe(false);
    }
  });

  it('words each state, and offline Pro is not expired', () => {
    expect(proView(status({ state: 'pro', active: true }))).toMatchObject({ tone: 'success', message: 'pro' });
    expect(proView(status({ state: 'pro', active: true, offlineUntil: 1 }))).toMatchObject({ tone: 'warning', message: 'offline' });
    expect(proView(status({ state: 'expired' }))).toMatchObject({ tone: 'warning', message: 'expired' });
    expect(proView(status({ state: 'revoked' }))).toMatchObject({ tone: 'danger', message: 'revoked' });
    expect(proView(status({ state: 'unverifiable', problem: 'keychain' }))).toMatchObject({ tone: 'warning', message: 'unverifiable', problem: 'keychain' });
  });

  it('has words for every state and problem in both languages', () => {
    for (const catalog of Object.values(catalogs)) {
      for (const key of ['free', 'pro', 'offline', 'expired', 'revoked', 'unverifiable'] as const) {
        expect(catalog.pro.states[key]).toBeTruthy();
        expect(catalog.pro.explain[key]).toBeTruthy();
      }
      for (const key of ['record', 'keychain', 'detached', 'slot'] as const) expect(catalog.pro.problems[key]).toBeTruthy();
    }
  });
});
