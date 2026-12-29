import AxeBuilder from '@axe-core/playwright';
import { expect, test } from '@playwright/test';
import { existsSync } from 'node:fs';
import { readFile, readdir } from 'node:fs/promises';
import path from 'node:path';
import { startDaemon } from './daemon-fixture';

for (const reference of ['owner/repo#42', 'ENG-123']) {
  test(`preview and attach ${reference} without submitting the draft`, async ({ page, baseURL }) => {
    const daemon = await startDaemon(new URL(baseURL!).origin);
    try {
      const { id } = await daemon.client.call('create_session', { workspace: daemon.workspace }) as { id: string };
      const linear = reference === 'ENG-123';
      const issue = { reference, title: 'Replace widget', body: 'Keep <b>markup</b> literal.', truncated: false };
      await page.route('**/call', async route => {
        const request = route.request();
        if (request.method() !== 'POST' || request.postDataJSON().command !== 'import_issue') return route.continue();
        expect(request.postDataJSON().args).toEqual({ reference, linearKey: linear ? 'offline-test-key' : null });
        await route.fulfill({ json: { ok: issue }, headers: { 'access-control-allow-origin': new URL(baseURL!).origin } });
      });
      await page.goto(daemon.url());
      await page.getByRole('navigation').getByRole('listitem').first().getByRole('button').first().click();
      const draft = page.getByRole('textbox', { name: 'Describe what you want to do' });
      await draft.fill('Keep tests.');
      await page.getByRole('button', { name: 'More actions' }).last().click();
      await page.getByRole('menuitem', { name: /Import issues/ }).click();
      const dialog = page.getByRole('dialog');
      await dialog.getByLabel('Issue URLs or identifiers').fill(reference);
      if (linear) await dialog.getByLabel('Linear personal API key').fill('offline-test-key');
      await dialog.getByRole('button', { name: 'Preview' }).click();
      await expect(dialog.getByText(issue.body)).toBeVisible();
      await expect(draft).toHaveValue('Keep tests.');
      await dialog.getByRole('button', { name: 'Add to draft' }).click();
      await expect(dialog).toHaveCount(0);
      await expect(draft).toHaveValue(/^Keep tests\.\n\nResolve the attached issue/);
      expect(await draft.inputValue()).toContain(reference);
      expect(await daemon.client.call('get_messages', { id })).toEqual([]);
      const dir = path.join(daemon.data, 'attachments');
      const files = await readdir(dir);
      expect(files).toHaveLength(1);
      expect(JSON.parse(await readFile(path.join(dir, files[0]), 'utf8'))).toEqual(issue);
      // The attachment can be taken back before sending.
      await page.getByRole('button', { name: /^Remove .*lumen-issue\.json/ }).click();
      await expect(page.getByRole('button', { name: /^Remove .*lumen-issue\.json/ })).toHaveCount(0);
    } finally { await daemon.close(); }
  });
}

test('several issues are attached together, and the draft survives Settings', async ({ page, baseURL }) => {
  const daemon = await startDaemon(new URL(baseURL!).origin);
  try {
    await daemon.client.call('create_session', { workspace: daemon.workspace });
    await page.route('**/call', async route => {
      const request = route.request();
      if (request.method() !== 'POST' || request.postDataJSON().command !== 'import_issue') return route.continue();
      const { reference } = request.postDataJSON().args;
      await route.fulfill({ json: { ok: { reference, title: `Title ${reference}`, body: 'Body', truncated: false } }, headers: { 'access-control-allow-origin': new URL(baseURL!).origin } });
    });
    await page.goto(daemon.url());
    await page.getByRole('navigation').getByRole('listitem').first().getByRole('button').first().click();
    const draft = page.getByRole('textbox', { name: 'Describe what you want to do' });
    await draft.fill('Keep tests.');
    await page.getByRole('button', { name: 'More actions' }).last().click();
    await page.getByRole('menuitem', { name: /Import issues/ }).click();
    const dialog = page.getByRole('dialog');
    await dialog.getByLabel('Issue URLs or identifiers').fill('owner/repo#1\nowner/repo#2');
    await dialog.getByRole('button', { name: 'Preview' }).click();
    await dialog.getByRole('button', { name: 'Add to draft' }).click();
    await expect(draft).toHaveValue(/Resolve the attached issues owner\/repo#1, owner\/repo#2/);
    const typed = await draft.inputValue();
    await page.getByRole('button', { name: 'Settings' }).click();
    await expect(draft).toHaveCount(0);
    await page.getByRole('button', { name: 'Back to the conversation' }).click();
    await expect(draft).toHaveValue(typed);
    await expect(page.getByRole('button', { name: /^Remove .*lumen-issue\.json/ })).toHaveCount(2);
  } finally { await daemon.close(); }
});

test('refused references and Cancel leave the draft alone, in Italian and from the keyboard', async ({ page, baseURL }) => {
  const daemon = await startDaemon(new URL(baseURL!).origin);
  try {
    await daemon.client.call('create_session', { workspace: daemon.workspace });
    // References the real service refuses before any network request.
    await page.goto(daemon.url({ locale: 'it' }));
    await page.getByRole('navigation').getByRole('listitem').first().getByRole('button').first().click();
    const draft = page.getByRole('textbox', { name: 'Descrivi cosa vuoi fare' });
    await draft.fill('Testo già scritto.');
    const trigger = page.getByRole('button', { name: 'Altre azioni' }).last();
    await trigger.press('Enter');
    await page.getByRole('menuitem', { name: /Importa issue/ }).press('Enter');
    const dialog = page.getByRole('dialog');
    const reference = dialog.getByLabel('Link o identificativi delle issue');
    for (const refused of ['https://github.com/owner/repo/pull/42', 'non-valido', 'https://github.com.evil/a/b/issues/1']) {
      await reference.fill(refused);
      await reference.press('Enter');
      await expect(dialog.getByRole('alert')).toHaveText('Inserisci un link alla issue, owner/repo#123 oppure un identificativo Linear.');
      await expect(reference).toBeFocused();
    }
    await reference.fill('ENG-1');
    await expect(dialog.getByRole('button', { name: 'Anteprima' })).toBeDisabled();
    // A preview takes the focus; Escape drops it and returns to the button.
    await page.route('**/call', async route => {
      const request = route.request();
      if (request.method() !== 'POST' || request.postDataJSON().command !== 'import_issue') return route.continue();
      await route.fulfill({ json: { ok: { reference: 'owner/repo#1', title: 'Titolo', body: '<script>alert(1)</script>', truncated: true } }, headers: { 'access-control-allow-origin': new URL(baseURL!).origin } });
    });
    await reference.fill('owner/repo#1');
    await reference.press('Enter');
    await expect(dialog.getByRole('region', { name: 'Titolo' })).toBeFocused();
    await expect(dialog.getByText('<script>alert(1)</script>')).toBeVisible();
    await expect(dialog.getByText('Anteprima ridotta.', { exact: false })).toBeVisible();
    expect((await new AxeBuilder({ page }).include('[role=dialog]').analyze()).violations.filter(v => v.impact === 'serious' || v.impact === 'critical')).toEqual([]);
    await page.keyboard.press('Escape');
    await expect(dialog).toHaveCount(0);
    await expect(trigger).toBeFocused();
    await expect(draft).toHaveValue('Testo già scritto.');
    expect(existsSync(path.join(daemon.data, 'attachments'))).toBe(false);
  } finally { await daemon.close(); }
});
