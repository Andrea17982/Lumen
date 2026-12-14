import { expect, test } from '@playwright/test';
import { readFile } from 'node:fs/promises';
import { seed } from '../support/transcript.mjs';
import { startPolarFixture } from '../support/polar-fixture.mjs';
import { startDaemon } from './daemon-fixture';

test.skip(process.platform !== 'win32', 'Windows daemon fixtures');

test('exports a masked chat and prints only masked project content', async ({ page, baseURL }) => {
  test.setTimeout(90000);
  const polar = await startPolarFixture();
  const daemon = await startDaemon(new URL(baseURL!).origin, { env: { LUMEN_TEST_PRO: '1', LUMEN_TEST_LICENSE_BASE: polar.base } });
  try {
    const { client } = daemon;
    const chat = await client.call('create_session', { workspace: daemon.workspace });
    const second = await client.call('create_session', { workspace: daemon.workspace });
    await expect(client.call('export_markdown', { id: chat.id, project: false, it: false })).rejects.toThrow('Pro required');
    await daemon.stop();
    seed(daemon.data, chat.id, [{ id: 'm', role: 'assistant', text: 'First sk-ant-private', activity: [
      { kind: 'file', text: 'Edit\n{"file_path":"a","old_string":"old","new_string":"new"}' },
      { kind: 'validation', text: 'failed\nAPI_KEY=private' },
    ] }]);
    seed(daemon.data, second.id, [{ id: 'n', role: 'user', text: 'Second ghp_private', activity: [] }]);
    await daemon.restart();
    polar.answers.activate = [200, { id: 'act-fixture', license_key_id: 'lk-1', label: 'fixture' }];
    polar.answers.validate = [200, polar.granted];
    await client.call('license_activate', { key: 'LUMEN-1C285B2D-6CE6-4BC7-B8BE-ADB6A7E304DA' });
    await client.call('update_session', { id: chat.id, title: 'Selected chat', pinned: true });
    await page.goto(daemon.url());
    await page.getByRole('navigation').getByRole('listitem').first().getByRole('button').first().click();
    const menu = page.locator('main header').getByRole('button', { name: 'More actions' });
    await menu.click();
    const download = page.waitForEvent('download');
    await page.getByRole('menuitem', { name: 'Chat · Markdown' }).click();
    const md = await readFile(await (await download).path(), 'utf8');
    expect(md).not.toContain('private');
    expect(md).toContain('First');
    expect(md).not.toContain('Second');
    await page.evaluate(() => {
      window.print = () => {
        const sheet = document.querySelector('#lumen-print')!;
        document.body.dataset.printed = sheet.textContent ?? '';
        document.body.append(sheet.cloneNode(true));
      };
    });
    await menu.click();
    await page.getByRole('menuitem', { name: /Project · Print to PDF/ }).click();
    await expect(page.locator('body')).toHaveAttribute('data-printed', /First/);
    const printed = await page.locator('body').getAttribute('data-printed');
    for (const value of ['Second', '-old', '+new', 'failed', '[REDACTED]']) expect(printed).toContain(value);
    expect(printed).not.toContain('private');
    await page.emulateMedia({ media: 'print' });
    await expect(page.locator('main')).toBeHidden();
    await expect(page.locator('#lumen-print')).toBeVisible();
    expect((await page.pdf()).subarray(0, 5).toString()).toBe('%PDF-');
  } finally {
    await daemon.close();
    await polar.close();
  }
});
