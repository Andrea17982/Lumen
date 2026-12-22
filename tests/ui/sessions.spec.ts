// M5 against the real daemon: projects, conversations in the sidebar (new, search, rename, pin,
// reorder, move, delete), the project panel, and a list of 500 conversations.
import AxeBuilder from '@axe-core/playwright';
import { expect, test, type Page } from '@playwright/test';
import { realpathSync } from 'node:fs';
import { mkdir, readFile } from 'node:fs/promises';
import path from 'node:path';
import { startDaemon } from './daemon-fixture';

test.describe.configure({ mode: 'serial' });

let daemon: Awaited<ReturnType<typeof startDaemon>>;
let other: string;
// The daemon keeps folders in their full form; temp paths can arrive in the short 8.3 form.
let otherReal: string;
let workspaceReal: string;
test.beforeAll(async ({ baseURL }) => {
  daemon = await startDaemon(new URL(baseURL!).origin);
  other = path.join(daemon.data, 'site');
  await mkdir(other);
  otherReal = realpathSync.native(other).toLowerCase();
  workspaceReal = realpathSync.native(daemon.workspace).toLowerCase();
});
test.afterAll(async () => daemon?.close());

type Row = { id: string; title: string; pinned: boolean; workspace: string; workspaceId: string | null };
const sessions = async () => (await daemon.client.call('list_sessions', { search: '', offset: 0 })) as Row[];
const nav = (page: Page) => page.getByRole('navigation', { name: 'Sessions' });
const rows = (page: Page) => nav(page).getByRole('listitem');

async function seriousViolations(page: Page) {
  const { violations } = await new AxeBuilder({ page }).withTags(['wcag2a', 'wcag2aa', 'wcag21aa', 'wcag22aa']).analyze();
  return violations.filter((v) => v.impact === 'serious' || v.impact === 'critical').map((v) => v.id);
}

test('a project is added from its folder and a new task starts in it', async ({ page }) => {
  await page.goto(daemon.url());
  await page.getByRole('button', { name: /^Project: Fixture/ }).click();
  page.once('dialog', (d) => d.accept(other));
  await page.getByRole('menuitem', { name: 'Add project…' }).click();
  await expect(page.getByRole('button', { name: /^Project: site/ })).toBeVisible();
  await expect(nav(page)).toContainText('No conversations yet');
  await page.getByRole('button', { name: 'New task' }).click();
  await expect(page.locator('main header h1')).toHaveText('New conversation');
  const created = (await sessions())[0];
  expect(created.workspace.toLowerCase()).toBe(otherReal);
  // Back to the first project: its own list, not this one.
  await page.getByRole('button', { name: /^Project: site/ }).click();
  await page.getByRole('menuitem', { name: 'Fixture' }).click();
  await expect(nav(page)).toContainText('No conversations yet');
  expect(await seriousViolations(page)).toEqual([]);
});

test('conversations are renamed, pinned, reordered, moved and deleted from the sidebar', async ({ page }) => {
  // The site project is added by the previous test through the UI; this test also runs alone.
  const workspaces = (await daemon.client.call('list_workspaces')) as { name: string }[];
  if (!workspaces.some((w) => w.name === 'site')) {
    await daemon.client.call('add_workspace', { name: 'site', folder: other });
  }
  for (const _ of [1, 2, 3]) await daemon.client.call('create_session', { workspace: daemon.workspace });
  const [c, b, a] = (await sessions()).filter((x) => x.workspace.toLowerCase() === workspaceReal);
  await daemon.client.call('update_session', { id: a.id, title: 'Alpha', pinned: false });
  await daemon.client.call('update_session', { id: b.id, title: 'Beta', pinned: false });
  await daemon.client.call('update_session', { id: c.id, title: 'Gamma', pinned: false });
  await page.goto(daemon.url());
  await expect(rows(page)).toHaveText([/Gamma/, /Beta/, /Alpha/]);

  // Rename inline.
  await rows(page).filter({ hasText: 'Alpha' }).hover();
  await rows(page).filter({ hasText: 'Alpha' }).getByRole('button', { name: 'More actions' }).click();
  await page.getByRole('menuitem', { name: 'Rename' }).click();
  await nav(page).getByRole('textbox', { name: 'Title' }).fill('Alpha renamed');
  await nav(page).getByRole('textbox', { name: 'Title' }).press('Enter');
  await expect(rows(page).filter({ hasText: 'Alpha renamed' })).toHaveCount(1);
  expect((await sessions()).find((x) => x.id === a.id)?.title).toBe('Alpha renamed');

  // Pin: it moves to its own group, first.
  await rows(page).filter({ hasText: 'Beta' }).getByRole('button', { name: 'More actions' }).click();
  await page.getByRole('menuitem', { name: 'Pin' }).click();
  await expect(nav(page).getByRole('heading').first()).toHaveText('Pinned');
  await expect(rows(page).first()).toContainText('Beta');

  // Reorder from the keyboard: Alt+Up moves Alpha above Gamma.
  await rows(page).filter({ hasText: 'Alpha renamed' }).getByRole('button').first().focus();
  await page.keyboard.press('Alt+ArrowUp');
  await expect(rows(page)).toHaveText([/Beta/, /Alpha renamed/, /Gamma/]);
  await page.reload();
  await expect(rows(page)).toHaveText([/Beta/, /Alpha renamed/, /Gamma/]);

  // Move Gamma to the other project: the conversation stays open and the project follows it.
  await rows(page).filter({ hasText: 'Gamma' }).getByRole('button').first().click();
  await expect(page.locator('main header h1')).toHaveText('Gamma');
  await rows(page).filter({ hasText: 'Gamma' }).getByRole('button', { name: 'More actions' }).click();
  await page.getByRole('menuitem', { name: 'Move to another project' }).click();
  await page.getByRole('alertdialog').getByRole('button', { name: 'Move' }).click();
  // The open project follows the moved conversation, so it stays visible here.
  await expect(page.getByRole('button', { name: /^Project: site/ })).toBeVisible();
  await expect(rows(page).filter({ hasText: 'Gamma' })).toHaveCount(1);
  expect((await sessions()).find((x) => x.id === c.id)?.workspace.toLowerCase()).toBe(otherReal);
  await expect(page.locator('main header h1')).toHaveText('Gamma');
  // Back in the original project, Gamma is no longer part of its list.
  await page.getByRole('button', { name: /^Project: site/ }).click();
  await page.getByRole('menuitem', { name: 'Fixture' }).click();
  await expect(rows(page).filter({ hasText: 'Gamma' })).toHaveCount(0);

  // Delete asks first.
  await rows(page).filter({ hasText: 'Alpha renamed' }).getByRole('button', { name: 'More actions' }).click();
  await page.getByRole('menuitem', { name: 'Delete' }).click();
  await page.getByRole('alertdialog').getByRole('button', { name: 'Delete' }).click();
  await expect(rows(page).filter({ hasText: 'Alpha renamed' })).toHaveCount(0);
  expect((await sessions()).some((x) => x.id === a.id)).toBe(false);
});

test('the project panel saves notes to LUMEN.md, and the sidebar hides with Ctrl+B', async ({ page }) => {
  await daemon.client.call('create_session', { workspace: daemon.workspace });
  await page.goto(daemon.url());
  await page.getByRole('button', { name: /^Project: / }).click();
  await page.getByRole('menuitem', { name: 'Fixture' }).click();
  await rows(page).first().getByRole('button').first().click();
  await page.getByRole('button', { name: 'Project details' }).click();
  const panel = page.getByRole('complementary', { name: 'Project details' });
  await panel.getByRole('textbox', { name: 'Notes for every agent' }).fill('Use pnpm. Never push to main.');
  await panel.getByRole('button', { name: 'Save notes' }).click();
  await expect(panel.getByText('Saved', { exact: true })).toBeVisible();
  expect(await readFile(path.join(daemon.workspace, 'LUMEN.md'), 'utf8')).toContain('Use pnpm. Never push to main.');
  await mkdir(path.join(daemon.workspace, 'src', 'ui'), { recursive: true });
  const scope = panel.getByRole('textbox', { name: /Subfolder/ });
  await scope.fill('../outside');
  await scope.press('Enter');
  await expect(panel.getByRole('alert')).toBeVisible();
  // Back to the project's notes, so the next error is not mistaken for this one.
  await scope.fill('');
  await scope.press('Enter');
  await expect(panel.getByRole('alert')).toHaveCount(0);
  await expect(panel.getByRole('textbox', { name: 'Notes for every agent' })).toHaveValue('Use pnpm. Never push to main.');
  // A folder created after the error opens on a second try.
  await scope.fill('later');
  await scope.press('Enter');
  await expect(panel.getByRole('alert')).toBeVisible();
  await mkdir(path.join(daemon.workspace, 'later'));
  await scope.press('Enter');
  await expect(panel.getByRole('alert')).toHaveCount(0);
  await scope.fill('src/ui');
  await panel.getByRole('button', { name: 'Open notes' }).click();
  const editor = panel.getByRole('textbox', { name: 'Notes for every agent' });
  await expect(editor).toHaveValue('');
  await editor.fill('Keep the focus ring.');
  await panel.getByRole('button', { name: 'Save notes' }).click();
  await expect(panel.getByText('Saved', { exact: true })).toBeVisible();
  expect(await readFile(path.join(daemon.workspace, 'src/ui/LUMEN.md'), 'utf8')).toBe('Keep the focus ring.');
  await scope.fill('');
  await panel.getByRole('button', { name: 'Open notes' }).click();
  await expect(editor).toHaveValue('Use pnpm. Never push to main.');
  await expect(panel.getByText('No checks found in this project.')).toBeVisible();
  await expect(panel.getByText('Nothing recorded yet.')).toHaveCount(0);
  expect(await seriousViolations(page)).toEqual([]);
  const before = await page.getByRole('button', { name: 'Hide sidebar' }).boundingBox();
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await page.keyboard.press('Control+b');
  await expect(nav(page)).toHaveCount(0);
  const toggle = page.getByRole('button', { name: 'Show sidebar' });
  expect(await toggle.boundingBox()).toEqual(before);
  await toggle.click();
  await expect(nav(page)).toBeVisible();
  const compose = page.getByRole('textbox', { name: 'Describe what you want to do' });
  const newTask = page.getByRole('button', { name: 'New task' });
  const badge = page.locator('main > header [data-tone]');
  const radius = () => compose.evaluate((el) => getComputedStyle(el.parentElement!).borderTopLeftRadius);
  expect(await radius()).toBe('6px');
  await expect(newTask).toHaveCSS('border-top-left-radius', '6px');
  await expect(badge).toHaveCSS('border-top-left-radius', '6px');
  await page.getByRole('button', { name: 'Settings', exact: true }).click();
  await page.getByRole('radio', { name: 'General' }).click({ force: true });
  await page.getByRole('radio', { name: 'Satin' }).click({ force: true });
  await page.getByRole('button', { name: 'Back to the conversation' }).click();
  expect(await radius()).toBe('10px');
  await expect(newTask).toHaveCSS('border-top-left-radius', '10px');
  await expect(badge).toHaveCSS('border-top-left-radius', '10px');
});

test('500 conversations: search finds one at once, and the rest come a page at a time', async ({ page }) => {
  test.setTimeout(120_000);
  for (let i = 0; i < 500; i++) {
    const chat = (await daemon.client.call('create_session', { workspace: daemon.workspace })) as { id: string };
    await daemon.client.call('update_session', { id: chat.id, title: `Task ${String(i).padStart(3, '0')}`, pinned: false });
  }
  await page.goto(daemon.url());
  await expect(rows(page).first()).toBeVisible();
  const first = await rows(page).count();
  expect(first).toBeLessThanOrEqual(100);
  await nav(page).getByRole('button', { name: 'Show more' }).click();
  await expect.poll(() => rows(page).count()).toBeGreaterThan(first);
  const start = Date.now();
  await page.keyboard.press('Control+k');
  await page.keyboard.type('Task 042');
  await expect(rows(page)).toHaveCount(1);
  await expect(rows(page).first()).toContainText('Task 042');
  expect(Date.now() - start).toBeLessThan(2_000);
  await rows(page).first().getByRole('button').first().click();
  await expect(page.locator('main header h1')).toHaveText('Task 042');
  await page.keyboard.press('Escape');
  await page.reload();
  await expect(rows(page).filter({ hasText: 'Task 042' })).toHaveCount(0);
  await expect(page.locator('main header h1')).toHaveText('Task 042');
});

test('a new task without a project is a chat of its own, and can move into a project', async ({ page }) => {
  await page.goto(daemon.url());
  await page.getByRole('button', { name: /^Project: / }).click();
  await page.getByRole('menuitem', { name: 'Chats without a project' }).click();
  await expect(page.getByRole('button', { name: 'Chats without a project' })).toBeVisible();
  // Every page: an earlier test leaves 500 conversations.
  const everything = async () => {
    const all: Row[] = [];
    for (let page: Row[] = []; all.length === 0 || page.length > 0; ) {
      page = (await daemon.client.call('list_sessions', { search: '', offset: all.length })) as Row[];
      all.push(...page);
      if (page.length === 0) break;
    }
    return all;
  };
  const chats = async () => (await everything()).filter((s) => s.workspace.toLowerCase().includes(`${path.sep}chats${path.sep}`));
  await page.getByRole('button', { name: 'New task' }).click();
  await expect(page.locator('main header h1')).toHaveText('New conversation');
  await expect.poll(async () => (await chats()).length).toBe(1);
  const [chat] = await chats();
  // A private, empty folder in Lumen's data directory, in no project.
  expect(chat.workspaceId).toBeNull();
  expect(chat.workspace.toLowerCase().startsWith(realpathSync.native(daemon.data).toLowerCase())).toBe(true);
  await expect(nav(page).locator('li[data-current]')).toHaveCount(1);
  expect(await seriousViolations(page)).toEqual([]);

  await nav(page).locator('li[data-current]').getByRole('button', { name: "More actions" }).click();
  await page.getByRole('menuitem', { name: 'Move to another project' }).click();
  await page.getByRole('alertdialog').getByRole('button', { name: 'Move' }).click();
  await expect.poll(async () => (await everything()).find((s) => s.id === chat.id)?.workspaceId).not.toBeNull();
  // The open conversation follows it into its project.
  await expect(page.getByRole('button', { name: /^Project: / })).toBeVisible();
  await expect(page.locator('main header h1')).toHaveText('New conversation');
});

test('a remembered conversation that was deleted is asked about once, not on every update', async ({ page }) => {
  const gone = (await daemon.client.call('create_session', { workspace: daemon.workspace })) as { id: string };
  await daemon.client.call('delete_session', { id: gone.id });
  await page.addInitScript((id) => localStorage.setItem('lumen.session', id), gone.id);
  let asked = 0;
  let listed = 0;
  page.on('request', (r) => {
    if (r.url().endsWith('/call') && r.postData()?.includes('"get_session"')) asked++;
    if (r.url().endsWith('/call') && r.postData()?.includes('"list_sessions"')) listed++;
  });
  await page.goto(daemon.url());
  await expect.poll(() => asked).toBe(1);
  // Each search reads the list again, and the shell watches the list.
  await page.keyboard.press('Control+k');
  for (const key of ['T', 'a', 's', 'k']) {
    const before = listed;
    await page.keyboard.type(key);
    await expect.poll(() => listed).toBeGreaterThan(before);
  }
  await page.waitForTimeout(1_000);
  expect(asked).toBe(1);
});
