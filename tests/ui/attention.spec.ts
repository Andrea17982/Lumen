// M4 against the real daemon and the offline CLI fixtures: Gatekeeper approvals (approve, reject,
// stop the turn) and native questions, including a secret answer that must leave no trace.
import AxeBuilder from '@axe-core/playwright';
import { expect, test, type Page } from '@playwright/test';
import { readdir, readFile } from 'node:fs/promises';
import path from 'node:path';
import { startDaemon } from './daemon-fixture';

test.skip(process.platform !== 'win32', 'CLI fixtures are Windows-only');
test.describe.configure({ mode: 'serial' });

const CLAUDE = 'Claude fixture';
const CODEX = 'Codex fixture';
const SECRET = 'fixture-secret-value';
let daemon: Awaited<ReturnType<typeof startDaemon>>;
let claudeId = '';
test.beforeAll(async ({ baseURL }) => {
  daemon = await startDaemon(new URL(baseURL!).origin);
  claudeId = ((await daemon.client.call('add_account', { name: CLAUDE, provider: 'claude' })) as { id: string }).id;
  await daemon.client.call('add_account', { name: CODEX, provider: 'gpt' });
});
test.afterAll(async () => daemon?.close());

/** A fresh conversation, opened with the requested access and account. */
async function open(page: Page, account: string | null, mode = 'ask') {
  const chat = (await daemon.client.call('create_session', { workspace: daemon.workspace })) as { id: string };
  await daemon.client.call('set_session_access_mode', { id: chat.id, mode });
  await page.goto(daemon.url());
  await page.getByRole('navigation').getByRole('listitem').first().getByRole('button').first().click();
  if (account) {
    // On a slow runner the option can be pressed while the list is still opening, and the
    // choice does not take: choose again until the agent and its model picker show.
    const agent = page.getByRole('button', { name: /Agent/ });
    await expect(async () => {
      if (!(await agent.textContent())?.includes(account)) {
        await agent.click();
        await page.getByRole('option', { name: account }).click({ timeout: 5_000 });
      }
      await expect(page.getByRole('button', { name: /Model/ })).toBeVisible({ timeout: 5_000 });
    }).toPass({ timeout: 30_000 });
  }
  return chat;
}

async function send(page: Page, text: string) {
  const box = page.getByRole('textbox', { name: 'Describe what you want to do' });
  await box.fill(text);
  await box.press('Enter');
}

const attention = (page: Page) => page.getByRole('region', { name: 'Needs your attention' });
const reply = (page: Page) => page.getByRole('log').getByRole('article').last();

async function seriousViolations(page: Page) {
  const { violations } = await new AxeBuilder({ page }).include('main').withTags(['wcag2a', 'wcag2aa', 'wcag21aa', 'wcag22aa']).analyze();
  return violations.filter((v) => v.impact === 'serious' || v.impact === 'critical').map((v) => v.id);
}

test('an approved command reaches the agent once, and the card says what it approves', async ({ page }) => {
  test.setTimeout(90_000);
  await open(page, CLAUDE);
  await send(page, 'APPROVAL_FIXTURE approve');
  const card = attention(page).getByRole('region', { name: 'Claude wants to run a command' });
  await expect(card).toBeVisible({ timeout: 30_000 });
  await expect(card.getByLabel('Command')).toHaveText('fixture-only: git status --short');
  await expect(card.getByText(/Expires in [45]:[0-9]{2}/)).toBeVisible();
  expect(await seriousViolations(page)).toEqual([]);
  await card.getByRole('button', { name: 'Approve once' }).click();
  await expect(reply(page).getByText('APPROVAL_FIXTURE_ALLOW')).toBeVisible({ timeout: 30_000 });
  await expect(attention(page)).toHaveCount(0);
});

test('a rejected command is denied, with the note going to the agent', async ({ page }) => {
  test.setTimeout(90_000);
  const chat = await open(page, CLAUDE);
  await send(page, 'APPROVAL_FIXTURE reject');
  const card = attention(page).getByRole('region', { name: 'Claude wants to run a command' });
  await expect(card).toBeVisible({ timeout: 30_000 });
  // Claude has no separate cancel: it would only deny, like Reject.
  await expect(card.getByRole('button', { name: 'Stop the turn' })).toHaveCount(0);
  await card.getByRole('textbox', { name: 'Note for the agent (optional)' }).fill('Not now');
  await card.getByRole('button', { name: 'Reject' }).click();
  await expect(reply(page).getByText('APPROVAL_FIXTURE_DENY')).toBeVisible({ timeout: 30_000 });
  const snapshot = (await daemon.client.call('gatekeeper_snapshot', { chat: chat.id })) as { requests: { status: string; note: string }[] };
  expect(snapshot.requests.map((r) => [r.status, r.note])).toEqual([['rejected', 'Not now']]);
});

test('Codex can be stopped from its approval card', async ({ page }) => {
  test.setTimeout(90_000);
  const chat = await open(page, CODEX);
  await send(page, 'APPROVAL_FIXTURE stop');
  const card = attention(page).getByRole('region', { name: 'Codex wants to run a command' });
  await expect(card).toBeVisible({ timeout: 30_000 });
  await card.getByRole('button', { name: 'Stop the turn' }).click();
  await expect(card).toHaveCount(0, { timeout: 30_000 });
  // The stopped turn is not continued by itself.
  await expect(attention(page).getByText(/This reply was interrupted|Lumen kept what it had written/)).toBeVisible();
  const snapshot = (await daemon.client.call('gatekeeper_snapshot', { chat: chat.id })) as { requests: { status: string }[] };
  expect(snapshot.requests.map((r) => r.status)).toEqual(['cancelled']);
});

test('a native question is answered from its card and the agent continues', async ({ page }) => {
  test.setTimeout(90_000);
  await open(page, CLAUDE);
  await send(page, 'QUESTION_FIXTURE');
  const card = attention(page).getByRole('form', { name: 'The agent has a question' });
  await expect(card).toBeVisible({ timeout: 30_000 });
  const send_ = card.getByRole('button', { name: 'Send answers' });
  await expect(send_).toBeDisabled();
  await card.getByText('Native', { exact: true }).click();
  await expect(card.getByRole('radio', { name: /Native/ })).toBeChecked();
  expect(await seriousViolations(page)).toEqual([]);
  await send_.click();
  await expect(reply(page).getByRole('heading', { name: 'A small, thoughtful plan' })).toBeVisible({ timeout: 30_000 });
  await expect(attention(page)).toHaveCount(0);
  expect((await readFile(path.join(daemon.workspace, 'answer-claude.txt'), 'utf8')).trim()).toBe('Native');
});

test('Codex Autopilot waits for an interactive choice and resumes the turn', async ({ page }) => {
  test.setTimeout(90_000);
  const chat = await open(page, null, 'autopilot');
  await send(page, 'Use Codex: research online sources and compare routing approaches. AUTOPILOT_FIXTURE_DECISION');
  const card = attention(page).getByRole('form', { name: 'The agent has a question' });
  await expect(card).toBeVisible({ timeout: 30_000 });
  const header = page.locator('main > header');
  await expect(header).toContainText('Waiting');
  expect(JSON.stringify(await daemon.client.call('get_messages', { id: chat.id }))).toContain('GPT Sol fixture · high');
  await expect(card.getByRole('radio')).toHaveCount(2);
  await expect(card.getByRole('button', { name: 'Send answers' })).toBeDisabled();
  await card.getByText('Quality', { exact: true }).click();
  await card.getByRole('button', { name: 'Send answers' }).click();
  await expect(reply(page).getByText('Priority confirmed.')).toBeVisible({ timeout: 30_000 });
  await expect(header).toContainText('Done');
  await expect(attention(page)).toHaveCount(0);
});

test('a secret answer reaches the agent and is kept nowhere else', async ({ page }) => {
  test.setTimeout(90_000);
  const chat = await open(page, CODEX);
  await send(page, 'SECRET_ASK_FIXTURE');
  const card = attention(page).getByRole('form', { name: 'The agent has a question' });
  await expect(card).toBeVisible({ timeout: 30_000 });
  const field = card.getByLabel('Your answer (not saved)');
  await expect(field).toHaveAttribute('type', 'password');
  await field.fill(SECRET);
  await card.getByRole('button', { name: 'Send answers' }).click();
  await expect(reply(page).getByText('SECRET_QUESTION_RECEIVED')).toBeVisible({ timeout: 30_000 });
  // Not in the page, its storage, the daemon's transcript or anything in its data directory.
  expect(await page.content()).not.toContain(SECRET);
  // page.content() shows attributes, not what a field holds: read every field's live value.
  expect(await page.evaluate(() => [...document.querySelectorAll('input, textarea')].map((e) => (e as HTMLInputElement).value).join('\n'))).not.toContain(SECRET);
  expect(await page.evaluate(() => JSON.stringify({ ...localStorage }) + JSON.stringify({ ...sessionStorage }))).not.toContain(SECRET);
  expect(JSON.stringify(await daemon.client.call('get_messages', { id: chat.id }))).not.toContain(SECRET);
  for (const file of await readdir(daemon.data, { recursive: true, withFileTypes: true })) {
    if (!file.isFile()) continue;
    const bytes = await readFile(path.join(file.parentPath, file.name)).catch(() => null);
    expect(bytes?.includes(SECRET) ?? false, `${file.name} holds the secret`).toBe(false);
  }
});

test('a reply stopped by the quota resumes once, on request, when the quota resets', async ({ page }) => {
  test.setTimeout(90_000);
  await open(page, CLAUDE);
  await send(page, 'QUOTA_RESET_FIXTURE');
  const resume = attention(page).getByRole('button', { name: /Resume when the quota resets/ });
  await expect(resume).toBeVisible({ timeout: 30_000 });
  // Nothing resumed by itself.
  expect((await readFile(path.join(daemon.workspace, 'quota-reset-attempts.txt'), 'utf8')).trim().split(/\r?\n/)).toEqual(['initial']);
  await resume.click();
  await expect(page.getByRole('log').getByText('RESUME_AFTER_QUOTA_OK')).toBeVisible({ timeout: 30_000 });
  expect((await readFile(path.join(daemon.workspace, 'quota-reset-attempts.txt'), 'utf8')).trim().split(/\r?\n/)).toEqual(['initial', 'resume']);
  await expect(resume).toHaveCount(0);
});

test('a scheduled resume can be cancelled right after it was scheduled', async ({ page }) => {
  test.setTimeout(90_000);
  await open(page, CLAUDE);
  await send(page, 'QUOTA_RESET_FIXTURE QUOTA_RESET_CANCEL');
  const resume = attention(page).getByRole('button', { name: /Resume when the quota resets/ });
  await expect(resume).toBeVisible({ timeout: 30_000 });
  const resumes = async () => (await readFile(path.join(daemon.workspace, 'quota-reset-attempts.txt'), 'utf8')).split(/\r?\n/).filter((line) => line.trim() === 'resume').length;
  const before = await resumes();
  await resume.click();
  // The scheduled card replaces the quota card: the press on Resume does not disable Cancel.
  const cancel = attention(page).getByRole('button', { name: 'Cancel', exact: true });
  await expect(cancel).toBeEnabled();
  await cancel.click();
  await expect(cancel).toHaveCount(0, { timeout: 10_000 });
  // Past the 5-second reset: nothing resumed.
  await page.waitForTimeout(7_000);
  expect(await resumes()).toBe(before);
});

test('a quota stop reads in Italian and lets the user choose another provider and model', async ({ page }) => {
  test.setTimeout(90_000);
  const chat = (await daemon.client.call('create_session', { workspace: daemon.workspace })) as { id: string };
  await daemon.client.call('set_session_access_mode', { id: chat.id, mode: 'ask' });
  await daemon.client.call('send_message', { id: chat.id, text: 'QUOTA_RESET_FIXTURE QUOTA_ELSEWHERE_UI', options: { mode: 'claude', accountId: claudeId, effort: '', accessMode: 'ask' } });
  const italian = daemon.url().replace('locale=en', 'locale=it');
  expect(italian).toContain('locale=it');
  await page.goto(italian);
  await page.getByRole('navigation').getByRole('listitem').first().getByRole('button').first().click();
  const region = page.getByRole('region', { name: 'Richiede la tua attenzione' });
  const elsewhere = region.getByRole('button', { name: 'Continua con un altro modello' });
  await expect(elsewhere).toBeVisible({ timeout: 30_000 });
  await expect(region.getByRole('button', { name: /Riprendi al ripristino della quota/ })).toBeVisible();
  // The stop reads in the app's language; the provider's own words follow, marked as its message.
  const note = page.getByRole('log').getByRole('note').filter({ hasText: 'Claude Code ha esaurito la quota.' });
  await expect(note).toContainText('Lumen non ha inviato di nuovo la richiesta');
  await expect(note).toContainText("Messaggio di Claude Code: You've hit your 5-hour usage limit");
  await expect(page.getByRole('log').getByText(/^Rate limit reached/)).toHaveCount(0);
  expect(await seriousViolations(page)).toEqual([]);
  await elsewhere.click();
  const composer = page.getByRole('form');
  await composer.getByRole('button', { name: /Agente/ }).click();
  await page.getByRole('option', { name: CODEX }).click();
  await expect(composer.getByRole('combobox', { name: 'Modello' })).toBeVisible();
  await composer.getByRole('button', { name: 'Continua il lavoro' }).click();
  await expect(page.getByRole('log').getByText('CONTINUED_ON_CODEX')).toBeVisible({ timeout: 30_000 });
  // A new turn elsewhere, not a replay: the Claude edit stays as it was.
  const attempts = (await readFile(path.join(daemon.workspace, 'quota-reset-attempts.txt'), 'utf8')).trim().split(/\r?\n/);
  expect(attempts.slice(-2)).toEqual(['initial', 'codex']);
  await expect(elsewhere).toHaveCount(0);
});

test("Auto's choice reads in Italian, runs the model picked instead and is proposed next time", async ({ page }) => {
  test.setTimeout(120_000);
  const settings = (await daemon.client.call('get_settings')) as Record<string, unknown>;
  await daemon.client.call('save_settings', { value: { ...settings, confirmAuto: true } });
  try {
    const request = 'Refactor the composer module. AUTO_CHOICE_UI';
    const ask = async () => {
      const chat = (await daemon.client.call('create_session', { workspace: daemon.workspace })) as { id: string };
      await daemon.client.call('set_session_access_mode', { id: chat.id, mode: 'read-only' });
      const plan = (await daemon.client.call('send_message', { id: chat.id, text: request, options: { mode: 'auto', effort: '', accessMode: 'read-only' } })) as { accountId: string };
      await page.goto(daemon.url().replace('locale=en', 'locale=it'));
      await page.getByRole('navigation').getByRole('listitem').first().getByRole('button').first().click();
      const card = page.getByRole('region', { name: 'La scelta di Auto' });
      await expect(card).toContainText('Va bene, o ne vuoi scegliere un altro?', { timeout: 30_000 });
      return { plan, card };
    };
    const first = await ask();
    await expect(first.card).toContainText('Lumen ha scelto');
    await expect(first.card).not.toContainText('In base a cosa hai scelto');
    expect(await seriousViolations(page)).toEqual([]);
    await first.card.getByRole('button', { name: 'Scegli un altro modello' }).click();
    // The same picker as after a quota stop, without Auto among the agents.
    const composer = page.getByRole('form');
    await expect(composer.getByText('Lumen lo ricorda per le richieste simili.')).toBeVisible();
    await composer.getByRole('button', { name: /Agente/ }).click();
    await expect(page.getByRole('option', { name: 'Auto' })).toHaveCount(0);
    await page.getByRole('option', { name: CLAUDE }).click();
    const model = composer.getByRole('combobox', { name: 'Modello' });
    await model.fill('Opus');
    await expect(page.getByRole('option', { name: /Opus/ })).toHaveCount(1);
    await page.getByRole('option', { name: 'Opus 5.5 fixture' }).click();
    await composer.getByRole('button', { name: 'Aggiorna modelli Claude Code' }).click();
    await expect(composer.getByText('Modelli Claude Code aggiornati.')).toBeVisible();
    await expect(model).toHaveValue('Opus 5.5 fixture');
    await composer.getByRole('button', { name: 'Usa questo modello' }).click();
    await expect(page.getByRole('log').getByText(/^Scelto /)).toBeVisible({ timeout: 30_000 });
    await expect(page.getByRole('region', { name: 'La scelta di Auto' })).toHaveCount(0);
    await expect.poll(() => daemon.client.call('auto_choices_count'), { timeout: 30_000 }).toBe(1);
    await expect.poll(async () => ((await daemon.client.call('__status')) as { idle: boolean }).idle, { timeout: 30_000 }).toBe(true);

    const second = await ask();
    expect(second.plan.accountId).toBe(claudeId);
    await expect(second.card).toContainText('Opus 5.5');
    await expect(second.card).toContainText('In base a cosa hai scelto per richieste simili.');
    await second.card.getByRole('button', { name: 'Va bene' }).click();
    await expect(page.getByRole('log').getByText('Scelta di Auto confermata')).toBeVisible({ timeout: 30_000 });
    await expect.poll(() => daemon.client.call('auto_choices_count'), { timeout: 30_000 }).toBe(2);
    await expect.poll(async () => ((await daemon.client.call('__status')) as { idle: boolean }).idle, { timeout: 30_000 }).toBe(true);
  } finally {
    await daemon.client.call('reset_auto_choices');
    await daemon.client.call('save_settings', { value: { ...(await daemon.client.call('get_settings') as Record<string, unknown>), confirmAuto: false } });
  }
});

// The real app at 150% text scale has a 827×547 CSS viewport. Six questions in a row must not
// turn the window into a question panel with a strip of conversation above it.
test.describe('a compact question panel', () => {
  test.use({ viewport: { width: 827, height: 547 } });

  test('six questions in a row keep the conversation visible', async ({ page }) => {
    test.setTimeout(120_000);
    await open(page, CLAUDE);
    await send(page, 'QUESTION_SEQUENCE_FIXTURE');
    for (let i = 1; i <= 6; i++) {
      const card = attention(page).getByRole('form', { name: 'The agent has a question' });
      await expect(card).toBeVisible({ timeout: 30_000 });
      await expect(card).toContainText(`Question ${i} of 6?`);
      const sizes = await page.evaluate(() => {
        const height = (selector: string) => document.querySelector(selector)?.getBoundingClientRect().height ?? 0;
        return {
          main: height('main'),
          panel: height('section[aria-label="Needs your attention"]'),
          transcript: document.querySelector('[role=log]')?.parentElement?.getBoundingClientRect().height ?? 0,
        };
      });
      expect(sizes.panel, `question ${i}: the panel takes half the window`).toBeLessThanOrEqual(sizes.main * 0.5);
      expect(sizes.transcript, `question ${i}: the conversation is still readable`).toBeGreaterThanOrEqual(120);
      await card.getByText('Option A', { exact: true }).click();
      await card.getByRole('button', { name: 'Send answers' }).click();
    }
    await expect(page.getByRole('log').getByText('SEQUENCE_ANSWERED')).toBeVisible({ timeout: 30_000 });
    await expect(attention(page)).toHaveCount(0);
  });
});

test('rewind shows what it undoes and gives the prompt back to edit', async ({ page }) => {
  test.setTimeout(90_000);
  await open(page, CLAUDE);
  await send(page, 'Rewind me');
  await expect(reply(page).getByRole('heading', { name: 'A small, thoughtful plan' })).toBeVisible({ timeout: 30_000 });
  const mine = page.getByRole('log').getByRole('article').first();
  await mine.hover();
  await mine.getByRole('button', { name: 'Rewind to here' }).click();
  const dialog = page.getByRole('alertdialog', { name: 'Rewind the conversation?' });
  await expect(dialog).toContainText('This message and the 1 after it are removed.');
  await expect(dialog).toContainText('Files in the project are not changed.');
  expect(await seriousViolations(page)).toEqual([]);
  await dialog.getByRole('button', { name: 'Rewind' }).click();
  await expect(page.getByText('No messages yet')).toBeVisible();
  await expect(page.getByRole('textbox', { name: 'Describe what you want to do' })).toHaveValue('Rewind me');
});

test('a conversation continues in a new one seeded from it', async ({ page }) => {
  test.setTimeout(90_000);
  await open(page, CLAUDE);
  await send(page, 'Compact me');
  await expect(reply(page).getByRole('heading', { name: 'A small, thoughtful plan' })).toBeVisible({ timeout: 30_000 });
  const list = async () => (await daemon.client.call('list_sessions', { search: '', offset: 0 })) as { id: string; title: string }[];
  const before = new Set((await list()).map((x) => x.id));
  await page.locator('main header').getByRole('button', { name: 'More actions' }).click();
  await page.getByRole('menuitem', { name: 'Continue in a new conversation' }).click();
  await expect.poll(async () => (await list()).filter((x) => !before.has(x.id)).length).toBe(1);
  const created = (await list()).find((x) => !before.has(x.id))!;
  // The daemon creates the continuation untitled and commits "… · continued" right after;
  // read the title only once it is committed, or the frozen value races that write.
  await expect.poll(async () => (await list()).find((x) => x.id === created.id)?.title).toBeTruthy();
  // The new conversation is the one now open; the old one is still there.
  await expect(page.locator('main header h1')).toHaveText((await list()).find((x) => x.id === created.id)!.title);
  await expect(page.locator('main').getByRole('status').filter({ hasText: 'conversation continues in' })).toContainText('The conversation continues in');
  expect((await list()).some((x) => x.title === 'Compact me')).toBe(true);
});

test('a change asked in Read only offers to allow file edits, once', async ({ page }) => {
  test.setTimeout(90_000);
  const chat = await open(page, CLAUDE, 'read-only');
  await send(page, 'Fix the typo in the README');
  await expect(reply(page).getByRole('heading', { name: 'A small, thoughtful plan' })).toBeVisible({ timeout: 30_000 });
  const offer = attention(page).getByText('This conversation is Read only, so nothing was changed.');
  await expect(offer).toBeVisible();
  expect(await seriousViolations(page)).toEqual([]);
  await attention(page).getByRole('button', { name: 'Allow file edits' }).click();
  await expect(offer).toHaveCount(0);
  const sessions = (await daemon.client.call('list_sessions', { search: '', offset: 0 })) as { id: string; accessMode: string }[];
  expect(sessions.find((x) => x.id === chat.id)?.accessMode).toBe('file-edits');
  await expect(page.getByRole('button', { name: /Access/ })).toContainText('File edits');
});

test('a question in Read only gets no offer to allow edits', async ({ page }) => {
  test.setTimeout(90_000);
  await open(page, CLAUDE, 'read-only');
  await send(page, 'What does this project do?');
  await expect(reply(page).getByRole('heading', { name: 'A small, thoughtful plan' })).toBeVisible({ timeout: 30_000 });
  await expect(attention(page)).toHaveCount(0);
});
