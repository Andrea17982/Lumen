// Activate Pro against the real daemon and a loopback Polar fixture: the 1.0 beta exposes Pro
// before sales open, then every licence state the daemon can decide (free, pro, offline, expired,
// revoked, unverifiable), renewal, a refund and the ways out (Deactivate, Remove from this PC).
import AxeBuilder from '@axe-core/playwright';
import { expect, test, type Page } from '@playwright/test';
import { startPolarFixture } from '../support/polar-fixture.mjs';
import { startDaemon } from './daemon-fixture';

test.skip(process.platform !== 'win32', 'CLI fixtures are Windows-only');
test.describe.configure({ mode: 'serial' });

const KEY = 'LUMEN-1C285B2D-6CE6-4BC7-B8BE-ADB6A7E304DA';
const PURCHASE = 'https://polar.sh/Andrea17982/lumen';
const settings = (page: Page) => page.getByRole('region', { name: 'Settings' });

test.describe('with the beta and no store configured', () => {
  let daemon: Awaited<ReturnType<typeof startDaemon>>;
  test.beforeAll(async ({ baseURL }) => {
    daemon = await startDaemon(new URL(baseURL!).origin, {
      // An explicit empty test URL keeps this test independent of any compile-time store URL.
      env: { LUMEN_TEST_PURCHASE_URL: '' },
    });
  });
  test.afterAll(async () => daemon?.close());

  test('Pro is visible as a beta preview and activation explains sales have not opened', async ({ page }) => {
    await page.goto(daemon.url());
    await page.getByRole('button', { name: 'Settings' }).click();
    await settings(page).getByRole('radio', { name: 'Pro' }).click({ force: true });
    const region = settings(page);
    await expect(region.getByText('Lumen Pro is not on sale yet. Activation will open here soon; nothing else changes.')).toBeVisible();
    await expect(region.getByRole('button', { name: 'Get Lumen Pro' })).toHaveCount(0);
    expect(await daemon.client.call('license_status')).toMatchObject({ available: true, state: 'free', active: false, purchaseUrl: null });
    await expect(daemon.client.call('license_purchase_url')).rejects.toThrow('not on sale yet');
    await expect(daemon.client.call('license_activate', { key: KEY })).rejects.toThrow('not on sale yet');
  });
});

test.describe('with the fixture and an insecure store URL', () => {
  let daemon: Awaited<ReturnType<typeof startDaemon>>;
  let polar: Awaited<ReturnType<typeof startPolarFixture>>;
  test.beforeAll(async ({ baseURL }) => {
    polar = await startPolarFixture();
    daemon = await startDaemon(new URL(baseURL!).origin, {
      env: { LUMEN_TEST_PRO: '1', LUMEN_TEST_LICENSE_BASE: polar.base, LUMEN_TEST_PURCHASE_URL: 'http://insecure.invalid/buy' },
    });
  });
  test.afterAll(async () => {
    await daemon?.close();
    await polar?.close();
  });

  test('an invalid purchase URL is discarded and the buy button stays hidden', async ({ page }) => {
    await page.goto(daemon.url());
    await page.getByRole('button', { name: 'Settings' }).click();
    const region = settings(page);
    await region.getByRole('radio', { name: 'Pro' }).click({ force: true });
    await expect(region.getByRole('heading', { name: 'Pro' })).toBeVisible();
    expect(await daemon.client.call('license_status')).toMatchObject({ available: true, purchaseUrl: null });
    await expect(region.getByText('Lumen Pro is not on sale yet. Activation will open here soon; nothing else changes.')).toBeVisible();
    await expect(region.getByRole('button', { name: 'Get Lumen Pro' })).toHaveCount(0);
    await expect(daemon.client.call('license_purchase_url')).rejects.toThrow('not on sale yet');
  });
});

test.describe('with Pro available and a configured store page', () => {
  let daemon: Awaited<ReturnType<typeof startDaemon>>;
  let polar: Awaited<ReturnType<typeof startPolarFixture>>;
  test.beforeAll(async ({ baseURL }) => {
    polar = await startPolarFixture();
    daemon = await startDaemon(new URL(baseURL!).origin, {
      env: { LUMEN_TEST_PRO: '1', LUMEN_TEST_LICENSE_BASE: polar.base, LUMEN_TEST_PURCHASE_URL: PURCHASE },
    });
  });
  test.afterAll(async () => {
    await daemon?.close();
    await polar?.close();
  });

  async function openPro(page: Page, locale = 'en') {
    await page.goto(daemon.url({ locale }));
    await page.getByRole('button', { name: locale === 'it' ? 'Impostazioni' : 'Settings' }).click();
    const region = page.getByRole('region', { name: locale === 'it' ? 'Impostazioni' : 'Settings' });
    // As in settings.spec: the segmented control's radio input is visually hidden under its label.
    await region.getByRole('radio', { name: 'Pro' }).click({ force: true });
    await expect(region.getByRole('heading', { name: 'Pro' })).toBeVisible();
    return region;
  }
  const status = (region: ReturnType<typeof settings>) => region.getByRole('status');

  test('free: a key is asked for, the store button opens the daemon URL, and a refused key says why', async ({ page }) => {
    const region = await openPro(page);
    await expect(region.getByText('Free', { exact: true })).toBeVisible();
    await expect(status(region)).toHaveText('Enter the key from your purchase email.');
    expect(await daemon.client.call('license_purchase_url')).toBe(PURCHASE);
    await region.getByRole('button', { name: 'Get Lumen Pro' }).click();
    await expect.poll(() => daemon.opened).toContain(PURCHASE);
    polar.answers.activate = [403, { error: 'NotPermitted', detail: 'License key activation limit reached' }];
    await region.getByLabel('License key').fill(KEY);
    await region.getByRole('button', { name: 'Activate' }).click();
    await expect(region.getByRole('alert')).toContainText('already on 4 PCs');
    // Kept for another try, never shown: the field is a password field.
    await expect(region.getByLabel('License key')).toHaveValue(KEY);
    await expect(region.getByLabel('License key')).toHaveAttribute('type', 'password');
    expect((await new AxeBuilder({ page }).include('[aria-labelledby="settings-title"]').analyze()).violations).toEqual([]);
  });

  test('pro: activation shows the hint, never the key, and Pro is on', async ({ page }) => {
    polar.answers.activate = [200, { id: 'act-fixture', license_key_id: 'lk-1', label: 'fixture' }];
    polar.answers.validate = [200, polar.granted];
    const region = await openPro(page);
    await region.getByLabel('License key').fill(`  ${KEY} `);
    await region.getByRole('button', { name: 'Activate' }).click();
    await expect(region.getByText('Pro', { exact: true }).first()).toBeVisible();
    await expect(status(region)).toHaveText('Pro features are on.');
    await expect(region.getByText('Key ending in 04DA')).toBeVisible();
    // The Activate button is gone: the focus moves to Check now, not to the page.
    await expect(region.getByRole('button', { name: 'Check now' })).toBeFocused();
    // No second purchase is offered while Pro is on.
    await expect(region.getByRole('button', { name: 'Get Lumen Pro' })).toHaveCount(0);
    await expect(page.locator('body')).not.toContainText('ADB6A7E3');
    expect(await daemon.client.call('license_status')).toMatchObject({ available: true, state: 'pro', active: true, keyHint: '04DA' });
    const activation = polar.seen.find((c) => c.name === 'activate' && c.body.key === KEY);
    expect(activation?.body.label).toMatch(/^Lumen on Windows/);
    expect(polar.seen.at(-1)).toMatchObject({ name: 'validate', body: { activation_id: 'act-fixture' } });
  });

  test('offline: Pro stays on with its end date, it is not expired', async ({ page }) => {
    polar.answers.validate = [503, {}];
    const region = await openPro(page);
    await region.getByRole('button', { name: 'Check now' }).click();
    await expect(region.getByText('Pro, offline')).toBeVisible();
    await expect(status(region)).toContainText('Pro stays on until');
    expect(await daemon.client.call('license_status')).toMatchObject({ state: 'pro', active: true });
  });

  test('expired, then revoked: Pro features off, nothing lost, the store answers again', async ({ page }) => {
    polar.answers.validate = [404, { error: 'ResourceNotFound', detail: 'License key has expired' }];
    const region = await openPro(page);
    await region.getByRole('button', { name: 'Check now' }).click();
    await expect(region.getByText('Expired', { exact: true })).toBeVisible();
    await expect(status(region)).toHaveText('Your Pro period has ended. Pro features are off; nothing is lost.');
    await expect(region.getByRole('button', { name: 'Get Lumen Pro' })).toBeVisible();
    expect(await daemon.client.call('license_status')).toMatchObject({ state: 'expired', active: false });
    // Italian, from the daemon's event after a check made elsewhere.
    polar.answers.validate = [404, { error: 'ResourceNotFound', detail: 'License key is revoked' }];
    const it = await openPro(page, 'it');
    await daemon.client.call('license_refresh');
    await expect(it.getByText('Non attiva', { exact: true })).toBeVisible();
    await expect(it.getByRole('status')).toHaveText('Questa chiave non funziona più. Le funzioni Pro sono spente; non si perde nulla.');
    polar.answers.validate = [200, polar.granted];
    await it.getByRole('button', { name: 'Controlla ora' }).click();
    await expect(it.getByRole('status')).toHaveText('Le funzioni Pro sono attive.');
  });

  test('deactivate frees the PC; offline, Remove from this PC is the way out', async ({ page }) => {
    const region = await openPro(page);
    polar.answers.deactivate = [503, {}];
    await region.getByRole('button', { name: 'Deactivate' }).click();
    await page.getByRole('alertdialog').getByRole('button', { name: 'Deactivate' }).click();
    await expect(region.getByRole('alert')).toContainText('stays on this PC');
    await region.getByRole('button', { name: 'Remove from this PC' }).click();
    await page.getByRole('alertdialog').getByRole('button', { name: 'Remove from this PC' }).click();
    await expect(region.getByText('Free', { exact: true })).toBeVisible();
    await expect(region.getByText('This PC may still count as one of the 4. Remove it in the Polar customer portal.')).toBeVisible();
    // A new activation, then a clean deactivation.
    polar.answers.deactivate = [204, null];
    await region.getByLabel('License key').fill(KEY);
    await region.getByRole('button', { name: 'Activate' }).click();
    await expect(status(region)).toHaveText('Pro features are on.');
    await region.getByRole('button', { name: 'Deactivate' }).click();
    await page.getByRole('alertdialog').getByRole('button', { name: 'Deactivate' }).click();
    await expect(status(region)).toHaveText('Enter the key from your purchase email.');
    expect(polar.seen.at(-1)).toMatchObject({ name: 'deactivate', body: { activation_id: 'act-fixture' } });
  });

  test('unverifiable: a key the store could not confirm stays off until it can', async ({ page }) => {
    polar.answers.validate = [502, {}];
    const region = await openPro(page);
    await region.getByLabel('License key').fill(KEY);
    await region.getByRole('button', { name: 'Activate' }).click();
    await expect(region.getByText('Not verified', { exact: true })).toBeVisible();
    await expect(status(region)).toHaveText('Lumen has not been able to check the key. Pro features are off until it can; nothing is lost.');
    expect(await daemon.client.call('license_status')).toMatchObject({ state: 'unverifiable', active: false });
    polar.answers.validate = [200, polar.granted];
    await region.getByRole('button', { name: 'Check now' }).click();
    await expect(status(region)).toHaveText('Pro features are on.');
  });

  test('a renewal extends the licence date and a refund revokes the key', async ({ page }) => {
    const region = await openPro(page);
    polar.answers.activate = [200, { id: 'act-fixture', license_key_id: 'lk-1', label: 'fixture' }];
    polar.answers.validate = [200, { ...polar.granted, expires_at: '2027-12-16T10:00:00Z' }];
    if (!(await daemon.client.call('license_status') as { active: boolean }).active) {
      const current = await daemon.client.call('license_status') as { state: string };
      if (current.state !== 'free') {
        await region.getByRole('button', { name: 'Deactivate' }).click();
        await page.getByRole('alertdialog').getByRole('button', { name: 'Deactivate' }).click();
      }
      await region.getByLabel('License key').fill(KEY);
      await region.getByRole('button', { name: 'Activate' }).click();
      await expect(status(region)).toHaveText('Pro features are on.');
    }
    polar.answers.validate = [200, { ...polar.granted, expires_at: '2027-12-16T10:00:00Z' }];
    await region.getByRole('button', { name: 'Check now' }).click();
    await expect(status(region)).toHaveText('Pro features are on.');
    await expect(region.getByText(/Valid until .*2027/)).toBeVisible();
    polar.answers.validate = [200, { ...polar.granted, expires_at: '2028-12-16T10:00:00Z' }];
    await region.getByRole('button', { name: 'Check now' }).click();
    await expect(region.getByText(/Valid until .*2028/)).toBeVisible();
    polar.answers.validate = [404, { error: 'ResourceNotFound', detail: 'License key is revoked' }];
    polar.answers.alone = [404, { error: 'ResourceNotFound', detail: 'License key is revoked' }];
    await region.getByRole('button', { name: 'Check now' }).click();
    await expect(region.getByText('Not active', { exact: true })).toBeVisible();
    await expect(status(region)).toHaveText('This key no longer works. Pro features are off; nothing is lost.');
    expect(await daemon.client.call('license_status')).toMatchObject({ state: 'revoked', active: false });
  });
});
