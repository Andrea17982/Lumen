import { expect, test } from '@playwright/test';
import { execFileSync } from 'node:child_process';
import { mkdir, readFile, writeFile } from 'node:fs/promises';
import path from 'node:path';
import { startDaemon } from './daemon-fixture';

test.skip(process.platform !== 'win32', 'Windows CLI fixtures');

for (const scenario of ['disabled', 'reasoning', 'model', 'codex', 'manual', 'issue with folder notes'] as const) {
  test(`Auto handles a persistent failure with escalation: ${scenario}`, async ({ baseURL }) => {
    test.setTimeout(90_000);
    const manual = scenario === 'manual';
    const escalates = !manual && scenario !== 'disabled';
    const daemon = await startDaemon(new URL(baseURL!).origin, {
      confirmAuto: manual,
      env: { LUMEN_FIXTURE_FIXED_EFFORT: scenario === 'model' ? '1' : '0' },
    });
    const { workspace, client } = daemon;
    try {
      execFileSync('git', ['init', '-q'], { cwd: workspace, windowsHide: true });
      await mkdir(path.join(workspace, '.lumen'), { recursive: true });
      await writeFile(path.join(workspace, '.lumen', 'diagnostics.json'), '{"servers":[]}');
      await writeFile(path.join(workspace, '.lumen', 'checks.json'), JSON.stringify([
        { name: 'Repair probe', command: 'node repair-probe.cjs', automatic: true },
      ]));
      await writeFile(path.join(workspace, 'repair-probe.cjs'), `
        if (require('node:fs').readFileSync('target.txt', 'utf8').trim() !== 'fixed') {
          console.log('REPAIR_PROBE_FAILED');
          process.exitCode = 1;
        }
      `);
      const account = await client.call('add_account', { name: 'Repair fixture', provider: scenario === 'codex' ? 'gpt' : 'claude' }) as { id: string };
      const settings = await client.call('get_settings') as Record<string, unknown>;
      await client.call('save_settings', { value: { ...settings, verifyChanges: true, intelligenceRepair: scenario !== 'disabled' } });
      const { id } = await client.call('create_session', { workspace }) as { id: string };
      const attachments: string[] = [];
      if (scenario === 'issue with folder notes') {
        await mkdir(path.join(workspace, 'src'));
        await client.call('save_project_context', { folder: workspace, scope: 'src', notes: 'SCOPED_REPAIR_RULE' });
        const data = Buffer.from(JSON.stringify({ reference: 'ENG-123', title: 'Fix typo', body: 'ISSUE_PROBE_TEXT' })).toString('base64');
        attachments.push(await client.call('save_attachment', { data, name: 'ENG-123.lumen-issue.json' }) as string);
      }
      const plan = await client.call('send_message', {
        id, text: attachments.length ? 'Fix the typo for src/ in target.txt' : 'Fix the typo in target.txt',
        options: { mode: 'auto', effort: '', accessMode: 'autopilot', attachments },
      }) as { model: string; effort: string };
      const pick = { accountId: account.id, model: 'claude-opus-5-5', effort: 'low' };
      if (manual) {
        await expect.poll(() => client.call('pending_questions')).toHaveLength(1);
        const [question] = await client.call('pending_questions') as string[];
        await client.call('answer_question', {
          id: question, answers: { choice: ['Choose another'], route: [JSON.stringify(pick)] },
        });
      }
      await expect.poll(async () => (await client.call('__status') as { idle: boolean }).idle, { timeout: 60_000 }).toBe(true);
      const messages = await client.call('get_messages', { id }) as { activity: { kind: string; text: string }[] }[];
      const steps = messages.at(-1)!.activity;
      if (attachments.length) {
        expect(steps.some(a => a.kind === 'memory-held' && a.text.includes('ISSUE_FACT'))).toBe(true);
        expect(steps.some(a => a.kind === 'memory-saved')).toBe(false);
      }
      const routes = (await readFile(path.join(workspace, 'routes.txt'), 'utf8')).trim().split(/\r?\n/);
      const initial = manual ? pick : plan;
      const first = `${initial.model}/${initial.effort}`;
      expect(routes.slice(0, 2)).toEqual([first, first]);
      expect(steps.filter(a => a.kind === 'repair-escalation')).toHaveLength(escalates ? 1 : 0);
      expect(steps.filter(a => a.kind === 'validation').map(a => JSON.parse(a.text).status))
        .toEqual(escalates ? ['failed', 'failed', 'passed'] : Array(4).fill('failed'));
      const { history, models } = await client.call('intelligence_status') as {
        history: { reason: string }[]; models: { runs: number; successes: number }[];
      };
      expect(models.filter(m => m.runs)).toMatchObject([{ runs: 1, successes: 0 }]);
      if (escalates) {
        expect(routes).toHaveLength(3);
        const [model, effort] = routes[2].split('/');
        if (scenario === 'model') {
          expect(model).not.toBe(plan.model);
          expect(effort).toBe(plan.effort);
          expect(history[0]?.reason).toBe('repeatedFailure');
        } else {
          expect(model).toBe(plan.model);
          expect(effort).toBe(plan.effort === 'low' ? 'medium' : 'high');
        }
      } else {
        expect(routes).toEqual(Array(4).fill(first));
      }
      if (attachments.length) {
        // The agent still remembers the issue: a follow-up without the file is held too.
        await writeFile(path.join(workspace, 'follow-up.txt'), '');
        await client.call('send_message', { id, text: 'Go ahead', options: { mode: 'auto', effort: '', accessMode: 'autopilot', attachments: [] } });
        await expect.poll(async () => (await client.call('__status') as { idle: boolean }).idle, { timeout: 60_000 }).toBe(true);
        const last = (await client.call('get_messages', { id }) as typeof messages).at(-1)!.activity;
        expect(last.some(a => a.kind === 'memory-held' && a.text.includes('FOLLOW_UP_FACT'))).toBe(true);
        expect(last.some(a => a.kind === 'memory-saved')).toBe(false);
      }
    } finally { await daemon.close(); }
  });
}

async function failingProject(daemon: Awaited<ReturnType<typeof startDaemon>>) {
  const { workspace, client } = daemon;
  execFileSync('git', ['init', '-q'], { cwd: workspace, windowsHide: true });
  await mkdir(path.join(workspace, '.lumen'), { recursive: true });
  await writeFile(path.join(workspace, '.lumen', 'diagnostics.json'), '{"servers":[]}');
  await writeFile(path.join(workspace, '.lumen', 'checks.json'), JSON.stringify([
    { name: 'Repair probe', command: 'node repair-probe.cjs', automatic: true },
  ]));
  await writeFile(path.join(workspace, 'repair-probe.cjs'), `
    if (require('node:fs').readFileSync('target.txt', 'utf8').trim() !== 'fixed') {
      console.log('REPAIR_PROBE_FAILED');
      process.exitCode = 1;
    }
  `);
  await client.call('add_account', { name: 'Repair fixture', provider: 'claude' });
  const settings = await client.call('get_settings') as Record<string, unknown>;
  await client.call('save_settings', { value: { ...settings, verifyChanges: true, intelligenceRepair: true } });
  const { id } = await client.call('create_session', { workspace }) as { id: string };
  return {
    id,
    send: (accessMode: string) => client.call('send_message', {
      id, text: 'Fix the typo in target.txt', options: { mode: 'auto', effort: '', accessMode, attachments: [] },
    }) as Promise<{ model: string; effort: string }>,
    idle: () => expect.poll(async () => (await client.call('__status') as { idle: boolean }).idle, { timeout: 60_000 }).toBe(true),
    routes: async () => (await readFile(path.join(workspace, 'routes.txt'), 'utf8').catch(() => '')).trim().split(/\r?\n/).filter(Boolean),
    steps: async () => (await client.call('get_messages', { id }) as { activity: { kind: string; text: string }[] }[]).at(-1)!.activity,
  };
}

test('one escalation and three corrections are the limit when nothing fixes the check', async ({ baseURL }) => {
  test.setTimeout(90_000);
  const daemon = await startDaemon(new URL(baseURL!).origin);
  try {
    const chat = await failingProject(daemon);
    await writeFile(path.join(daemon.workspace, 'never-fixed.txt'), '');
    await chat.send('autopilot');
    await chat.idle();
    const routes = await chat.routes();
    expect(routes).toHaveLength(4);
    expect(routes[1]).toBe(routes[0]);
    expect(routes[2]).not.toBe(routes[0]);
    expect(routes[3]).toBe(routes[2]);
    expect((await chat.steps()).filter(a => a.kind === 'repair-escalation')).toHaveLength(1);
  } finally { await daemon.close(); }
});

test('a refused stronger model costs no correction, and the original one finishes them', async ({ baseURL }) => {
  test.setTimeout(90_000);
  const daemon = await startDaemon(new URL(baseURL!).origin, { env: { LUMEN_FIXTURE_FIXED_EFFORT: '1' } });
  try {
    const chat = await failingProject(daemon);
    await writeFile(path.join(daemon.workspace, 'never-fixed.txt'), '');
    await writeFile(path.join(daemon.workspace, 'refuse-model.txt'), '');
    await chat.send('autopilot');
    await chat.idle();
    const routes = await chat.routes();
    const [first] = routes;
    expect(routes).toEqual([first, first, routes[2], first, first]);
    expect(routes[2]).not.toBe(first);
    const steps = await chat.steps();
    expect(steps.filter(a => a.kind === 'repair-escalation')).toHaveLength(1);
    expect(steps.filter(a => a.kind === 'validation')).toHaveLength(4);
  } finally { await daemon.close(); }
});

test('Stop during the escalated correction runs nothing more, also after a restart', async ({ baseURL }) => {
  test.setTimeout(120_000);
  const daemon = await startDaemon(new URL(baseURL!).origin);
  try {
    const chat = await failingProject(daemon);
    await writeFile(path.join(daemon.workspace, 'hold.txt'), '');
    const plan = await chat.send('autopilot');
    await expect.poll(async () => (await chat.routes()).length, { timeout: 60_000 }).toBe(3);
    await daemon.client.call('cancel_run', { id: chat.id });
    await chat.idle();
    await daemon.stop();
    await daemon.restart();
    await chat.idle();
    expect(await chat.routes()).toHaveLength(3);
    expect((await readFile(path.join(daemon.workspace, 'target.txt'), 'utf8')).trim()).toBe('broken');
    const { status } = (await daemon.client.call('list_sessions', { search: '', offset: 0 }) as { id: string; status: string }[]).find(s => s.id === chat.id)!;
    expect(status).toBe('interrupted');
    // The next request starts again from Auto's own choice, not from the stronger route.
    await writeFile(path.join(daemon.workspace, 'target.txt'), 'fixed');
    const next = await chat.send('autopilot');
    expect([next.model, next.effort]).toEqual([plan.model, plan.effort]);
    await chat.idle();
    expect((await chat.routes())[3]).toBe(`${plan.model}/${plan.effort}`);
  } finally { await daemon.close(); }
});

test('checks ask before each attempt, and refusing them never escalates', async ({ baseURL }) => {
  test.setTimeout(90_000);
  const daemon = await startDaemon(new URL(baseURL!).origin);
  try {
    const chat = await failingProject(daemon);
    await chat.send('file-edits');
    let previous = '';
    for (const answer of ['Run', 'Skip']) {
      let question = '';
      await expect.poll(async () => {
        question = (await daemon.client.call('pending_questions') as string[]).find(q => q !== previous) ?? '';
        return question;
      }, { timeout: 60_000 }).not.toBe('');
      previous = question;
      await daemon.client.call('answer_question', { id: question, answers: { checks: [answer] } });
    }
    await chat.idle();
    const routes = await chat.routes();
    expect(routes).toHaveLength(2);
    expect(routes[1]).toBe(routes[0]);
    const steps = await chat.steps();
    expect(steps.filter(a => a.kind === 'repair-escalation')).toHaveLength(0);
    expect(steps.filter(a => a.kind === 'validation').map(a => JSON.parse(a.text).status)).toEqual(['failed', 'unavailable']);
  } finally { await daemon.close(); }
});
