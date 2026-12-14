import { expect, test } from '@playwright/test';
import { seed, transcript } from '../support/transcript.mjs';
import { startPolarFixture } from '../support/polar-fixture.mjs';
import { startDaemon } from './daemon-fixture';

test.skip(process.platform !== 'win32', 'Windows daemon fixtures');

test('search a large archive and jump to an older message', async ({ page, baseURL }) => {
  test.setTimeout(120000);
  const polar = await startPolarFixture();
  const daemon = await startDaemon(new URL(baseURL!).origin, { env: { LUMEN_TEST_PRO: '1', LUMEN_TEST_LICENSE_BASE: polar.base } });
  try {
    const chat = await daemon.client.call('create_session', { workspace: daemon.workspace });
    const args = { query: 'session', agent: '', since: 0, until: Date.now(), offset: 0 };
    await expect(daemon.client.call('search_chats', args)).rejects.toThrow('Pro required');
    await daemon.stop();
    seed(daemon.data, chat.id, transcript(5000, 5));
    await daemon.restart();
    polar.answers.activate = [200, { id: 'act-fixture', license_key_id: 'lk-1', label: 'fixture' }];
    polar.answers.validate = [200, polar.granted];
    await daemon.client.call('license_activate', { key: 'LUMEN-1C285B2D-6CE6-4BC7-B8BE-ADB6A7E304DA' });
    const start = Date.now();
    const first = await daemon.client.call('search_chats', args);
    console.log('5000 cold search ms', Date.now() - start);
    expect(first).toHaveLength(21);
    expect((await daemon.client.call('search_chats', { ...args, offset: 20 }))[0]).toEqual(first[20]);
    await page.goto(daemon.url());
    await page.getByText('Search all chats', { exact: true }).first().click();
    await page.locator('details input[type=search]').fill('zebrafirst');
    await page.getByRole('button', { name: /ZEBRAFIRST/ }).click();
    await expect(page.getByRole('log').getByRole('article')).toHaveCount(5000, { timeout: 60000 });
    await expect(page.locator('#message-m-00000')).toBeFocused();
    await expect(page.locator('#message-m-00000')).toBeInViewport();
  } finally {
    await daemon.close();
    await polar.close();
  }
});
