import { expect, test } from '@playwright/test';
import { startPolarFixture } from '../support/polar-fixture.mjs';
import { startDaemon } from './daemon-fixture';

test.skip(process.platform !== 'win32', 'Windows daemon fixtures');

test('local history records a fixture run and filters by project', async ({ page, baseURL }) => {
  test.setTimeout(90000);
  const polar = await startPolarFixture();
  const daemon = await startDaemon(new URL(baseURL!).origin, { env: { LUMEN_TEST_PRO: '1', LUMEN_TEST_LICENSE_BASE: polar.base } });
  try {
    const { client } = daemon;
    await expect(client.call('usage_history', { days: 7 })).rejects.toThrow('Pro required');
    polar.answers.activate = [200, { id: 'act-fixture', license_key_id: 'lk-1', label: 'fixture' }];
    polar.answers.validate = [200, polar.granted];
    await client.call('license_activate', { key: 'LUMEN-1C285B2D-6CE6-4BC7-B8BE-ADB6A7E304DA' });
    const account = await client.call('add_account', { name: 'Offline', provider: 'claude' });
    const chat = await client.call('create_session', { workspace: daemon.workspace });
    await client.call('send_message', { id: chat.id, text: 'Hello', options: { mode: 'claude', accountId: account.id, model: 'sonnet', effort: 'low', accessMode: 'read-only' } });
    await expect.poll(() => client.call('usage_history', { days: 7 }), { timeout: 45000 }).toEqual(expect.arrayContaining([expect.objectContaining({ account: account.id, project: chat.workspace, estimate: expect.any(Number), reported: null }), expect.objectContaining({ account: account.id, project: null, quota: 90 })]));
    await page.goto(daemon.url());
    await page.getByText('Usage and quota', { exact: true }).click();
    await expect(page.getByText(/OpenCode has no comparable tokens/)).toBeVisible();
    await page.getByRole('combobox', { name: 'Project', exact: true }).selectOption(chat.workspace);
    await expect(page.getByText(/Reported input/)).toBeVisible();
    await expect(page.getByText(/Peak quota used/)).toHaveCount(0);
  } finally {
    await daemon.close();
    await polar.close();
  }
});
