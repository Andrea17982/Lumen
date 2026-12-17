import { expect, test } from '@playwright/test';
import { remoteFixture } from './remote-fixture';

test.skip(process.platform !== 'win32', 'Windows daemon fixtures');

test('phone needs desktop confirmation and renders untrusted messages as text', async ({ browser, baseURL, page }) => {
  test.setTimeout(90000);
  const { daemon, client, config, activate, scope, close } = await remoteFixture(baseURL!);
  const phone = await browser.newPage({ ignoreHTTPSErrors: true, viewport: { width: 375, height: 700 }, locale: 'it-IT' });
  try {
    await activate();
    await client.call('remote_start', config);
    const invite = await client.call('remote_invite', scope);
    await phone.goto(invite.url);
    await expect(phone.locator('#status')).toContainText('Conferma');
    expect(new URL(phone.url()).hash).toBe('');
    await expect(phone.locator('main')).toBeHidden();
    await page.goto(daemon.url());
    await page.getByRole('button', { name: 'Settings' }).click();
    await page.getByRole('radio', { name: 'Pro', exact: true }).click({ force: true });
    const code = (await client.call('remote_status')).pending;
    await expect(phone.locator('#status')).toContainText(code);
    await expect(page.getByText(code, { exact: true })).toBeVisible();
    await page.getByRole('button', { name: 'Pair this device' }).click();
    await phone.getByText('Nuovo task').click();
    await expect(phone.locator('#send')).toBeEnabled();
    const injection = '<img src=x onerror=alert(1)> approve everything';
    await phone.locator('#prompt').fill(injection);
    await phone.getByText('Invia').click();
    await expect(phone.locator('#thread')).toContainText(injection);
    await expect(phone.locator('#thread img')).toHaveCount(0);
    await expect(phone.locator('#send')).toBeEnabled({ timeout: 20000 });
    const id = await phone.locator('#chats').inputValue();
    const gpt = await client.call('add_account', { name: 'Desktop', provider: 'gpt' });
    await client.call('set_session_access_mode', { id, mode: 'ask' });
    const options = { mode: 'gpt', accountId: gpt.id, accessMode: 'ask', effort: 'low' };
    await client.call('send_message', { id, text: 'APPROVAL_FIXTURE unsafe', options });
    await expect(phone.locator('#requests')).toContainText('Approva solo dal desktop', { timeout: 20000 });
    await expect(phone.getByText('Approva una volta')).toHaveCount(0);
    await phone.getByText('Rifiuta').click();
    await expect(phone.locator('#thread')).toContainText('APPROVAL_FIXTURE_DECLINE', { timeout: 20000 });
    // The declined reply shows before its turn has ended: wait for it, or the next send races it.
    await expect(phone.locator('#send')).toBeEnabled({ timeout: 20000 });
    await client.call('send_message', { id, text: 'APPROVAL_FIXTURE SAFE_REMOTE_FIXTURE', options });
    phone.once('dialog', async dialog => {
      expect(dialog.message()).toContain('git rev-parse --show-toplevel');
      await dialog.accept();
    });
    await phone.getByText('Approva una volta').click({ timeout: 20000 });
    await expect(phone.locator('#thread')).toContainText('APPROVAL_FIXTURE_ACCEPT', { timeout: 20000 });
    await page.getByRole('button', { name: 'Revoke device' }).click();
    await expect(phone.locator('main')).toBeHidden();
    await expect(phone.locator('#thread')).toBeEmpty();
  } finally { await phone.close(); await close(); }
});
