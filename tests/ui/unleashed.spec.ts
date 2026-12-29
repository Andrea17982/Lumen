import { expect, test } from '@playwright/test';
import { once } from 'node:events';
import { writeFile } from 'node:fs/promises';
import { createServer } from 'node:http';
import path from 'node:path';
import { startDaemon } from './daemon-fixture';

test('UnleashedAPI uses the plan catalog, manual effort and emergency pin', async ({ page, baseURL }) => {
  const requests: { model: string; reasoning?: { effort: string }; input: unknown[] }[] = [];
  const server = createServer(async (req, res) => {
    res.setHeader('content-type', 'application/json');
    if (req.headers.authorization !== 'Bearer fixture-key') return res.writeHead(401).end();
    switch (req.url) {
      case '/unleashedapi/models':
        return res.end(JSON.stringify({ data: [
          { id: 'plain' },
          { id: 'deep-pro', reasoning_efforts: ['off', 'high'], reasoning_default: 'high' },
        ] }));
      case '/unleashedapi/usage':
        return res.end(JSON.stringify({ monthly: { pct: 32 } }));
      case '/unleashedapi/responses': {
        let body = '';
        for await (const chunk of req) body += chunk;
        requests.push(JSON.parse(body));
        if (requests.length === 1) {
          return res.end(JSON.stringify({ status: 'completed', output: [
            { type: 'function_call', call_id: 'read', name: 'lumen_read_file', arguments: JSON.stringify({ path: 'example.txt' }) },
          ] }));
        }
        return res.end(JSON.stringify({ status: 'completed', output: [
          { type: 'message', content: [{ text: 'Fixture reply' }] },
        ] }));
      }
      default:
        res.writeHead(404).end();
    }
  });
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  const address = server.address();
  if (!address || typeof address === 'string') throw new Error('Missing fixture port');
  const daemon = await startDaemon(new URL(baseURL!).origin, {
    env: { LUMEN_TEST_API_BASE: `http://127.0.0.1:${address.port}/` },
  });
  try {
    const { client, workspace } = daemon;
    await writeFile(path.join(workspace, 'example.txt'), 'fixture-file-contents');
    const { id } = await client.call('add_account', { name: 'Plan', provider: 'unleashedapi' });
    await client.call('save_api_key', { id, secret: 'fixture-key' });
    await client.call('create_session', { workspace });
    await page.goto(daemon.url());
    await page.getByRole('navigation').getByRole('listitem').first().getByRole('button').first().click();
    await page.getByRole('button', { name: /Agent/ }).click();
    await page.getByRole('option', { name: 'Plan', exact: true }).click();
    const model = page.getByRole('combobox', { name: 'Model' });
    await expect(model).toHaveValue('plain');
    const effort = page.getByRole('button', { name: /Reasoning effort/ });
    await expect(effort).toHaveCount(0);
    await model.fill('deep');
    await page.getByRole('option', { name: 'deep-pro' }).click();
    await effort.click();
    await page.getByRole('option', { name: 'off', exact: true }).click();
    const box = page.getByRole('textbox', { name: 'Describe what you want to do' });
    await box.fill('Read example.txt');
    await box.press('Enter');
    await expect(page.getByText('Fixture reply')).toBeVisible();
    expect(requests[0]).toMatchObject({ model: 'deep-pro', reasoning: { effort: 'off' } });
    expect(requests[1].reasoning?.effort).toBe('off');
    expect(requests[1].input.at(-1)).toMatchObject({
      type: 'function_call_output', call_id: 'read', output: expect.stringContaining('fixture-file-contents'),
    });
    await page.getByRole('button', { name: 'Settings' }).click();
    await expect(page.getByRole('switch', { name: /Only for emergencies/ })).toBeChecked();
    await expect(page.getByRole('meter').first()).toHaveAttribute('aria-valuenow', '32');
    await page.getByRole('button', { name: /Emergency model/ }).click();
    await page.getByRole('option', { name: 'plain', exact: true }).click();
    await expect.poll(() => client.call('get_settings')).toMatchObject({ emergencyModels: { unleashedapi: 'plain' } });
    const chat = await client.call('create_session', { workspace });
    await client.call('send_message', { id: chat.id, text: 'Explain this architecture', options: { mode: 'auto', effort: '' } });
    await expect.poll(() => requests.length).toBe(3);
    expect(requests[2].model).toBe('plain');
    expect(requests[2].reasoning).toBeUndefined();
  } finally {
    server.close();
    await daemon.close();
  }
});
