// Temporary: README screenshots from the real client and daemon with seeded demo data.
import { expect, test } from '@playwright/test';
import { DatabaseSync } from 'node:sqlite';
import path from 'node:path';
import { writeFile } from 'node:fs/promises';
import { seed } from '../support/transcript.mjs';
import { startDaemon } from './daemon-fixture';

test.use({ viewport: { width: 1360, height: 860 }, deviceScaleFactor: 2 });
test.setTimeout(180_000);

const answer = `The error disappears because \`LoginForm\` keeps it in component state, and the route remounts the form on refresh. I moved it into the form store, which already survives remounts.

### What changed

- \`src/auth/LoginForm.tsx\` reads \`error\` from \`useFormStore\` instead of \`useState\`.
- \`src/auth/store.ts\` clears the error only on a new submit, not on mount.
- A test covers the refresh case, using the screenshot you attached as the expected state.

\`\`\`ts
const error = useFormStore((s) => s.errors.login);
useEffect(() => () => clearOnSubmitOnly(), []);
\`\`\`

**Checked:** \`npm test\` (148 passed), \`npm run lint\`. Not checked: Safari.`;

const activity = [
  { kind: 'model', text: 'claude · sonnet · medium' },
  { kind: 'tool', text: 'Read\n{"file_path":"src/auth/LoginForm.tsx"}' },
  { kind: 'tool', text: 'Read\n{"file_path":"src/auth/store.ts"}' },
  { kind: 'file', text: JSON.stringify([{ path: 'src/auth/LoginForm.tsx', kind: 'update' }, { path: 'src/auth/store.ts', kind: 'update' }, { path: 'src/auth/LoginForm.test.tsx', kind: 'add' }]) },
  { kind: 'command', text: 'npm test\n148 passed' },
];

test('docs screenshots', async ({ page, baseURL }) => {
  const daemon = await startDaemon(new URL(baseURL!).origin);
  try {
    await daemon.client.call('add_account', { name: 'Claude', provider: 'claude' });
    await daemon.client.call('add_account', { name: 'ChatGPT', provider: 'gpt' });
    const titles = ['Login error lost on refresh', 'Upgrade to React 19', 'Why is the cart total off by one cent?', 'Add dark mode to the checkout'];
    const ids: string[] = [];
    for (const _ of titles) ids.push(((await daemon.client.call('create_session', { workspace: daemon.workspace })) as { id: string }).id);
    await daemon.stop();
    const db = new DatabaseSync(path.join(daemon.data, 'lumen.db'));
    db.prepare("UPDATE workspaces SET name='storefront', folder='D:\\code\\storefront'").run();
    titles.forEach((title, i) => {
      db.prepare("UPDATE sessions SET title=?, status='completed', pinned=?, workspace='D:\\code\\storefront', updated_at=? WHERE id=?").run(title, i === 0 ? 1 : 0, 1_764_000_000_000 - i * 60_000, ids[i]);
    });
    db.prepare("UPDATE sessions SET access_mode='autopilot' WHERE id=?").run(ids[0]);
    db.close();
    seed(daemon.data, ids[0], [
      { id: 'demo-1', role: 'user', text: 'The login form loses its error message when I refresh the page. Find out why and fix it.', activity: [] },
      { id: 'demo-2', role: 'assistant', text: answer, activity },
    ]);
    await daemon.restart();

    const out = path.resolve('docs/images');
    await writeFile(path.join(daemon.data, 'login-error.png'), Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==', 'base64'));
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      await page.goto(daemon.url());
      await page.getByText('Login error lost on refresh').first().click();
      await expect(page.getByRole('log').getByText('What changed')).toBeVisible();
      await page.locator('input[type=file]').setInputFiles(path.join(daemon.data, 'login-error.png'));
      await page.getByRole('textbox', { name: 'Describe what you want to do' }).fill('Now add the same check to the sign-up form');
      await page.mouse.move(0, 0);
      await page.waitForTimeout(600);
      await page.screenshot({ path: path.join(out, scheme === 'light' ? 'conversation.png' : 'conversation-dark.png') });
    }
    await page.emulateMedia({ colorScheme: 'light' });
    await page.goto(daemon.url());
    await page.getByRole('button', { name: 'Settings' }).click();
    await page.waitForTimeout(800);
    await page.screenshot({ path: path.join(out, 'accounts.png') });
    await page.getByRole('region', { name: 'Settings' }).getByRole('radio', { name: 'General' }).click({ force: true });
    await page.waitForTimeout(800);
    await page.screenshot({ path: path.join(out, 'settings.png') });
  } finally {
    await daemon.close();
  }
});
