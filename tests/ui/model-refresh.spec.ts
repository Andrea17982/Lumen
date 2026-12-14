import { expect, test } from '@playwright/test';
import { writeFile } from 'node:fs/promises';
import path from 'node:path';
import { startDaemon } from './daemon-fixture';

test.skip(process.platform !== 'win32', 'Windows daemon fixtures');

test('refreshes the selected Codex account without replacing the chosen model', async ({ page, baseURL }) => {
  test.setTimeout(60000);
  const daemon = await startDaemon(new URL(baseURL!).origin);
  try {
    const account = await daemon.client.call('add_account', { name: 'ChatGPT fixture', provider: 'gpt' });
    await daemon.client.call('create_session', { workspace: daemon.workspace });
    await page.goto(daemon.url());
    await page.getByRole('navigation').getByRole('listitem').first().getByRole('button').first().click();
    await page.getByRole('button', { name: /Agent/ }).click();
    await page.getByRole('option', { name: 'ChatGPT fixture' }).click();
    const model = page.getByRole('combobox', { name: 'Model' });
    await expect(model).toHaveValue('GPT Sol fixture');
    await writeFile(path.join(daemon.data, 'accounts', account.id, 'astra-refresh-fixture'), '');
    const refresh = page.getByRole('button', { name: 'Refresh ChatGPT models' });
    await refresh.click();
    await expect(page.getByText('ChatGPT models refreshed.')).toBeVisible();
    await expect(refresh).toBeEnabled();
    await expect(model).toHaveValue('GPT Sol fixture');
    await model.fill('6.3');
    await page.getByRole('option', { name: 'GPT-6.3-Astra' }).click();
    await expect(model).toHaveValue('GPT-6.3-Astra');
  } finally { await daemon.close(); }
});
