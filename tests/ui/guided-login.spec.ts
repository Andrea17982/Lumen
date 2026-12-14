import { expect, test } from '@playwright/test';
import { startDaemon } from './daemon-fixture';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { daemonClient } from '../daemon-harness.mjs';

test.skip(process.platform !== 'win32', 'Offline Windows CLI fixtures');

test('Droid receives only the official login command, never pasted text', async () => {
  const data = await mkdtemp(path.join(tmpdir(), 'lumen-login-'));
  await writeFile(path.join(data, 'droid.cmd'), [
    '@echo off', 'echo Run /login to sign in', 'set /p ANSWER=',
    'if not "%ANSWER%"=="/login" exit /b 2',
    'echo https://app.factory.ai/login?state=fixture', 'set /p WAIT=', 'exit /b 3',
  ].join('\r\n'));
  const client = await daemonClient(data, path.resolve('src-tauri/target/debug/lumen-daemon.exe'), {
    cleanEnv: true, useFixtures: false, env: { PATH: [data, path.join(process.env.SystemRoot!, 'System32')].join(';') },
  });
  const daemon = client.start();
  try {
    await client.ready();
    const { id } = await client.call('add_account', { name: 'Factory fixture', provider: 'droid' });
    await client.call('login_start', { id });
    await expect.poll(async () => (await client.call('login_state', { id })).phase, { timeout: 15000 }).toBe('browser');
    await expect(client.call('login_code', { id, code: 'untrusted' })).rejects.toThrow();
    await client.call('login_cancel', { id });
    await expect.poll(async () => (await client.call('login_state', { id })).phase).toBe('cancelled');
  } finally {
    await client.call('__shutdown').catch(() => daemon.kill());
    if (daemon.exitCode === null && daemon.signalCode === null) await new Promise(resolve => daemon.once('exit', resolve));
    await rm(data, { recursive: true, force: true, maxRetries: 5 });
  }
});

test('official CLI sign-ins stay in the app and never echo the OpenCode key', async ({ page, baseURL }) => {
  test.setTimeout(90000);
  const daemon = await startDaemon(new URL(baseURL!).origin, { welcome: true });
  const call = daemon.client.call.bind(daemon.client);
  try {
    for (const provider of ['cursor','antigravity']) {
      const { id } = await call('add_account', { provider, name: provider });
      expect((await call('account_cli', { id })).inAppSignIn).toBe(true);
      await call('login_start', { id });
      await expect.poll(async () => (await call('login_state', { id })).phase, { timeout: 20000 }).toBe('done');
      await expect(call('login_code', { id, code: 'not-accepted' })).rejects.toThrow();
    }
    await call('onboarding_state', { action: 'skipSetup' });
    const { id } = await call('add_account', { provider: 'opencode', name: 'Go fixture' });
    await page.goto(daemon.url());
    await page.getByRole('button', { name: 'Settings' }).click();
    const card = page.getByRole('listitem', { name: /Go fixture/ });
    await card.getByRole('button', { name: 'More actions' }).click();
    await page.getByRole('menuitem', { name: 'Sign in again' }).click();
    const key = page.getByLabel('OpenCode Go API key');
    await expect(key).toHaveAttribute('type','password');
    expect(await call('login_state', { id })).toMatchObject({ phase: 'code', hasLink: false });
    await key.fill('offline-only-fixture-key');
    await key.press('Enter');
    await expect.poll(async () => (await call('login_state', { id })).phase, { timeout: 20000 }).toBe('done');
    await expect(key).toHaveCount(0);
    expect(JSON.stringify(await call('login_state', { id }))).not.toContain('offline-only-fixture-key');
    await expect(card).toContainText('Connected');
  } finally { await daemon.close(); }
});
