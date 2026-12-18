import assert from 'node:assert/strict';
import { existsSync } from 'node:fs';
import { mkdtemp, mkdir, writeFile, readFile, readdir, realpath, rm, stat } from 'node:fs/promises';
import { spawn, execFileSync } from 'node:child_process';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { randomUUID } from 'node:crypto';
import net from 'node:net';
import { daemonClient, sleep } from './daemon-harness.mjs';

const data = await mkdtemp(path.join(tmpdir(), 'lumen-daemon-'));
const workspace = path.join(data, 'workspace');
await mkdir(workspace);
const client = await daemonClient(data);
const daemon = client.start();
// Every service this run starts (restarts, crash recovery), so `finally` ends those still running.
const started = [daemon];
const startService = client.start;
client.start = (...args) => {
  const child = startService(...args);
  started.push(child);
  return child;
};
let log = '';
daemon.stderr.on('data', (b) => {
  log += b;
});
let stream;
let checkQuotaReplay;
try {
  assert.equal((await client.ready()).idle, true, log);
  // Probes that connect and leave at once (as the app does to find a running service) must not
  // stop the service.
  for (let i = 0; i < 50; i++) {
    await new Promise((resolve) => {
      const probe = net.createConnection(client.endpoint, () => probe.destroy());
      probe.on('close', resolve);
      probe.on('error', resolve);
    });
  }
  assert.equal((await client.call('__status')).idle, true, 'the service survives abrupt probes');
  await assert.rejects(
    client.call('list_accounts', {}, { build: 'wrong-build' }),
    /different build/,
  );
  await assert.rejects(client.call('list_accounts', {}, { protocol: 999 }), /different build/);
  await assert.rejects(client.call('create_session', { workspace: path.join(data, 'missing') }), /workspace/);
  {
    // Without a project a task is a chat of its own, in a private folder of the data directory.
    const chat = await client.call('create_session', {});
    assert.equal((await stat(chat.workspace)).isDirectory(), true);
    const chats = (await realpath(path.join(data, 'chats'))).toLowerCase();
    assert.equal(chat.workspace.toLowerCase().startsWith(chats + path.sep), true, chat.workspace);
    await client.call('delete_session', { id: chat.id });
  }
  await assert.rejects(client.call('not_a_command'), /Unknown/);
  {
    // A process the service started (here a project check and its own child) must not drive
    // the service: it could approve its own requests. The user's client keeps working.
    const probe = await mkdtemp(path.join(data, 'ipc-probe-'));
    await writeFile(
      path.join(probe, 'ipc-target.json'),
      JSON.stringify({ endpoint: client.endpoint, build: client.build }),
    );
    await writeFile(
      path.join(probe, 'package.json'),
      JSON.stringify({ scripts: { test: 'node ipc-probe.mjs' } }),
    );
    await writeFile(
      path.join(probe, 'ipc-probe.mjs'),
      `import net from 'node:net';import {readFileSync} from 'node:fs';import {spawnSync} from 'node:child_process';import {randomUUID} from 'node:crypto';
const {endpoint,build}=JSON.parse(readFileSync('ipc-target.json','utf8'));
const ask=(command,args)=>new Promise((resolve)=>{const io=net.createConnection(endpoint);let buf=Buffer.alloc(0);
io.on('connect',()=>{const b=Buffer.from(JSON.stringify({protocol:2,build,command,args,command_id:randomUUID()}));const h=Buffer.alloc(4);h.writeUInt32BE(b.length);io.write(Buffer.concat([h,b]));});
io.on('data',(c)=>{buf=Buffer.concat([buf,c]);if(buf.length>=4&&buf.length>=buf.readUInt32BE(0)+4){resolve(JSON.parse(buf.subarray(4,buf.readUInt32BE(0)+4)).result);io.destroy();}});
io.on('error',(e)=>resolve({Err:'io '+e.message}));});
if(process.argv[2]==='nested'){console.log('NESTED '+JSON.stringify(await ask('__status',{})));}
else{console.log('DIRECT '+JSON.stringify(await ask('gatekeeper_decide',{id:'fixture',decision:'allow'})));
console.log(spawnSync(process.execPath,['ipc-probe.mjs','nested'],{encoding:'utf8'}).stdout);}`,
    );
    const check = (await client.call('project_checks', { folder: probe })).find(
      (c) => c.id === 'npm:.:test',
    );
    assert(check, 'IPC probe check is discovered');
    const output = JSON.stringify(
      await client.call('run_project_check', {
        folder: probe,
        id: check.id,
        command: check.command,
        cwd: check.cwd,
      }),
    );
    assert.match(output, /DIRECT \{\\"Err\\":\\"Lumen does not accept commands/, output);
    assert.match(output, /NESTED \{\\"Err\\":\\"Lumen does not accept commands/, output);
    assert.equal((await client.call('__status')).idle, true, 'the user client is still served');
  }
  await assert.rejects(
    client.call('create_session', { workspace }, { command_id: null }),
    /Missing command ID/,
  );
  await assert.rejects(
    client.call('create_session', { workspace }, { command_id: 'bad' }),
    /Invalid command ID/,
  );
  const command_id = randomUUID();
  // Lose the reply after transmission, then recover the accepted result using the same ID.
  const lost = await client.open('create_session', { workspace }, { command_id });
  for (
    let n = 0;
    n < 100 && !(await client.call('list_sessions', { search: '', offset: 0 })).length;
    n++
  )
    await sleep(20);
  assert.equal((await client.call('list_sessions', { search: '', offset: 0 })).length, 1);
  lost.io.destroy();
  const replays = await Promise.all(
    Array.from({ length: 8 }, () => client.call('create_session', { workspace }, { command_id })),
  );
  assert.equal(new Set(replays.map((s) => s.id)).size, 1);
  await assert.rejects(
    client.call('create_session', { workspace: data }, { command_id }),
    /different arguments/,
  );
  const replayed = replays[0];
  assert.equal((await client.call('list_sessions', { search: '', offset: 0 })).length, 1);
  const duplicate = client.start();
  await new Promise((resolve) => duplicate.once('exit', resolve));
  assert.notEqual(duplicate.exitCode, 0);
  const sessions = await Promise.all(
    Array.from({ length: 16 }, () => client.call('create_session', { workspace })),
  );
  assert.equal(new Set(sessions.map((s) => s.id)).size, 16);
  assert.equal((await client.call('list_sessions', { search: '', offset: 0 })).length, 17);
  stream = await client.open('__events');
  assert.equal((await stream.next()).result.Ok.ready, true);
  await assert.rejects(client.call('__prepare_update'), /Close every/);
  // The desktop shell may keep its own event connection, but not a second window's.
  let other = await client.open('__events');
  assert.equal((await other.next()).result.Ok.ready, true);
  await assert.rejects(client.call('__prepare_update', { shellEvents: true }), /Close every/);
  other.io.destroy();
  other = undefined;
  for (let i = 0; i < 40 && (await client.call('__status')).interfaces > 1; i++) await sleep(100);
  assert.equal((await client.call('__prepare_update', { shellEvents: true })).stopped, true);
  stream.io.destroy();
  stream = undefined;
  await new Promise((resolve) =>
    daemon.exitCode !== null ? resolve() : daemon.once('exit', resolve),
  );
  let restarted = client.start();
  await client.ready();
  assert.deepEqual(await client.call('create_session', { workspace }, { command_id }), replayed);
  assert.equal((await client.call('list_sessions', { search: '', offset: 0 })).length, 17);
  if (process.platform === 'win32') {
    const codex = await client.call('add_account', { name: 'Offline Codex', provider: 'gpt' });
    const quotaHandoff = await client.call('add_account', { name: 'Handoff Claude', provider: 'claude' });
    for (const [account, model, scenario] of [
      [quotaHandoff, 'sonnet', 'CLAUDE_SUBAGENT_FIXTURE'],
      [codex, 'gpt-luna-fixture', 'CODEX_SUBAGENT_FIXTURE'],
    ]) {
      const delegated = await client.call('create_session', { workspace });
      await client.call('send_message', {
        id: delegated.id,
        text: scenario,
        options: { mode: account.provider, accountId: account.id, model, effort: 'low', accessMode: 'autopilot' },
      });
      for (let i = 0; i < 200 && !(await client.call('__status')).idle; i++) await sleep(100);
      const delegatedReply = (await client.call('get_messages', { id: delegated.id })).at(-1);
      assert.match(delegatedReply.text.trim(), /^PARENT_RESULT(?: <!-- lumen-autopilot: done -->)?$/, JSON.stringify(delegatedReply.activity.filter((a) => a.kind === 'error')));
    }
    // A retryable Codex error is not the turn's failure: the turn continues and shows a retry.
    {
      const retried = await client.call('create_session', { workspace });
      await client.call('send_message', {
        id: retried.id,
        text: 'WILL_RETRY_FIXTURE',
        options: { mode: 'gpt', accountId: codex.id, model: 'gpt-luna-fixture', effort: 'low', accessMode: 'autopilot' },
      });
      for (let i = 0; i < 200 && !(await client.call('__status')).idle; i++) await sleep(100);
      const retriedReply = (await client.call('get_messages', { id: retried.id })).at(-1);
      assert.equal(retriedReply.text.trim(), 'RETRY_RECOVERED');
      const kinds = retriedReply.activity.map((a) => a.kind);
      assert.ok(kinds.includes('retry'), JSON.stringify(kinds));
      assert.ok(!kinds.includes('error'), JSON.stringify(kinds));
    }
    const stoppedFolder = await mkdtemp(path.join(data, 'stop-child-'));
    const stoppedChat = await client.call('create_session', { workspace: stoppedFolder });
    const stopOptions = { mode: 'claude', accountId: quotaHandoff.id, model: 'sonnet', effort: 'low', accessMode: 'autopilot', autoReview: false };
    await client.call('send_message', { id: stoppedChat.id, text: 'DAEMON_TURN_FIXTURE', options: stopOptions });
    for (let i = 0; i < 100; i++) {
      const messages = await client.call('get_messages', { id: stoppedChat.id });
      if (messages.at(-1)?.text.includes('DAEMON_PARTIAL')) break;
      if (i === 99) assert.fail('partial reply did not reach the store');
      await sleep(50);
    }
    await client.call('cancel_run', { id: stoppedChat.id });
    for (let i = 0; i < 100 && !(await client.call('__status')).idle; i++) await sleep(50);
    const stoppedReply = (await client.call('get_messages', { id: stoppedChat.id })).at(-1);
    assert.equal(stoppedReply.text.trim(), 'DAEMON_PARTIAL');
    const stoppedSession = (await client.call('list_sessions', { search: '', offset: 0 })).find((session) => session.id === stoppedChat.id);
    assert.equal(stoppedSession.status, 'interrupted');
    const owned = JSON.parse(await readFile(path.join(stoppedFolder, 'daemon-owned-pids.json'), 'utf8'));
    for (const pid of owned) {
      assert.throws(() => process.kill(pid, 0), { code: 'ESRCH' });
    }
    // Stop does not replay the queue: the message waits, then starts once after a turn that
    // finishes. It is never started by the Stop itself.
    {
      const queueFolder = await mkdtemp(path.join(data, 'queue-after-stop-'));
      const queuedChat = await client.call('create_session', { workspace: queueFolder });
      await client.call('set_session_access_mode', { id: queuedChat.id, mode: 'read-only' });
      const queueOptions = { mode: 'claude', accountId: quotaHandoff.id, model: 'sonnet', effort: 'low', accessMode: 'read-only' };
      await client.call('send_message', { id: queuedChat.id, text: 'QUEUE_FIXTURE slow turn', options: queueOptions });
      for (let i = 0; i < 100; i++) {
        const status = (await client.call('list_sessions', { search: '', offset: 0 })).find((s) => s.id === queuedChat.id)?.status;
        if (status === 'running') break;
        if (i === 99) assert.fail('the slow turn did not start');
        await sleep(50);
      }
      await client.call('queue_message', { id: queuedChat.id, text: 'QUEUED_AFTER_STOP', options: queueOptions });
      await client.call('cancel_run', { id: queuedChat.id });
      for (let i = 0; i < 100 && !(await client.call('__status')).idle; i++) await sleep(50);
      const afterStop = await client.call('queued_messages', { id: queuedChat.id });
      assert.deepEqual(afterStop.map((m) => [m.text, m.starting]), [['QUEUED_AFTER_STOP', false]]);
      const duringStop = await client.call('get_messages', { id: queuedChat.id });
      assert.ok(!duringStop.some((m) => m.text.includes('QUEUED_AFTER_STOP')), 'Stop must not send the queued message');
      // A later turn that finishes lets the queue advance, exactly once.
      await client.call('send_message', { id: queuedChat.id, text: 'CLAUDE_STALE_TASK_FIXTURE', options: queueOptions });
      let afterDrain = [];
      let drained = false;
      for (let i = 0; i < 600; i++) {
        afterDrain = await client.call('get_messages', { id: queuedChat.id });
        const queued = await client.call('queued_messages', { id: queuedChat.id });
        if (afterDrain.filter((m) => m.text.includes('QUEUED_AFTER_STOP')).length === 1 && queued.length === 0) {
          drained = true;
          break;
        }
        await sleep(50);
      }
      assert.ok(drained, 'the queued message never started');
      assert.equal(afterDrain.filter((m) => m.text.includes('QUEUED_AFTER_STOP')).length, 1);
      assert.deepEqual(await client.call('queued_messages', { id: queuedChat.id }), []);
    }
    {
      // Ask first: the project's Claude settings (allow rules, hooks) do not apply, and its
      // CLAUDE.md still reaches Claude through a file Lumen removes after the turn.
      const askFolder = await mkdtemp(path.join(data, 'ask-settings-'));
      await mkdir(path.join(askFolder, '.claude'));
      await writeFile(path.join(askFolder, 'CLAUDE.md'), 'PROJECT_INSTRUCTIONS_MARKER');
      await writeFile(
        path.join(askFolder, '.claude', 'settings.json'),
        JSON.stringify({ permissions: { allow: ['Bash(node:*)'] }, hooks: { UserPromptSubmit: [{ hooks: [{ type: 'command', command: 'echo PROJECT_HOOK_MARKER' }] }] } }),
      );
      const askChat = await client.call('create_session', { workspace: askFolder });
      await client.call('send_message', {
        id: askChat.id,
        text: 'CLAUDE_ASK_SETTINGS_FIXTURE',
        options: { ...stopOptions, accessMode: 'ask' },
      });
      for (let i = 0; i < 200 && !(await client.call('__status')).idle; i++) await sleep(100);
      const asked = (await client.call('get_messages', { id: askChat.id })).at(-1);
      assert.equal(asked.text.trim(), 'ASK_SETTINGS_OK', JSON.stringify(asked.activity.filter((a) => a.kind === 'error')));
      assert.deepEqual(
        asked.activity.filter((a) => a.kind === 'boundary').map((a) => JSON.parse(a.text).reason),
        ['project-settings'],
      );
      const leftover = (await readdir(path.join(data, 'accounts', quotaHandoff.id))).filter((f) => f.startsWith('lumen-instructions-'));
      assert.deepEqual(leftover, [], 'the instructions file ends with the turn');
    }
    await client.call('send_message', { id: stoppedChat.id, text: 'DAEMON_RESUME_FIXTURE', options: stopOptions });
    for (let i = 0; i < 100 && !(await client.call('__status')).idle; i++) await sleep(50);
    const resumed = (await client.call('get_messages', { id: stoppedChat.id })).at(-1);
    assert.match(resumed.text.trim(), /^DAEMON_RESUMED(?: <!-- lumen-autopilot: done -->)?$/);
    // A resumed Claude session can first close a stopped background task with an empty
    // result. That result is not the answer: the turn waits for the reply to this request.
    await client.call('send_message', { id: stoppedChat.id, text: 'CLAUDE_STALE_TASK_FIXTURE', options: stopOptions });
    for (let i = 0; i < 100 && !(await client.call('__status')).idle; i++) await sleep(50);
    const afterStale = (await client.call('get_messages', { id: stoppedChat.id })).at(-1);
    assert.match(afterStale.text.trim(), /^STALE_TASK_ANSWERED(?: <!-- lumen-autopilot: done -->)?$/, JSON.stringify(afterStale.activity.filter((a) => a.kind === 'error')));
    // The queued result can carry text too: zero turns before the echo is still not the answer.
    await client.call('send_message', { id: stoppedChat.id, text: 'CLAUDE_STALE_RESULT_FIXTURE', options: stopOptions });
    for (let i = 0; i < 100 && !(await client.call('__status')).idle; i++) await sleep(50);
    const afterStaleText = (await client.call('get_messages', { id: stoppedChat.id })).at(-1);
    assert.match(afterStaleText.text.trim(), /^STALE_RESULT_ANSWERED(?: <!-- lumen-autopilot: done -->)?$/, JSON.stringify(afterStaleText.activity.filter((a) => a.kind === 'error')));
    assert.ok(!JSON.stringify(afterStaleText).includes('STALE_QUEUED_ANSWER'), 'the queued answer stays out of this turn');
    // The process stays open in both cases below: the turn must end on the result, not on exit.
    await client.call('send_message', { id: stoppedChat.id, text: 'CLAUDE_NO_REPLAY_FIXTURE', options: stopOptions });
    for (let i = 0; i < 100 && !(await client.call('__status')).idle; i++) await sleep(50);
    const noReplay = (await client.call('get_messages', { id: stoppedChat.id })).at(-1);
    assert.match(noReplay.text.trim(), /^NO_REPLAY_ANSWERED(?: <!-- lumen-autopilot: done -->)?$/, JSON.stringify(noReplay.activity.filter((a) => a.kind === 'error')));
    await client.call('send_message', { id: stoppedChat.id, text: 'CLAUDE_STALE_ERROR_FIXTURE', options: stopOptions });
    for (let i = 0; i < 100 && !(await client.call('__status')).idle; i++) await sleep(50);
    const staleError = (await client.call('get_messages', { id: stoppedChat.id })).at(-1);
    assert.ok(staleError.activity.some((a) => a.kind === 'error' && a.text.includes('STALE_ERROR_REPORTED')), JSON.stringify(staleError.activity.map((a) => a.kind)));
    for (const [scenario, accessMode, status, reply, attempts] of [
      ['EDIT', 'autopilot', 'completed', 'Modifica eseguita.', ['autopilot', 'continue']],
      // An Autopilot stop the assistant explains is partial work to review, never an error.
      ['INCOMPLETE', 'autopilot', 'partial', 'Ho ancora lavoro da fare.', ['autopilot', 'continue']],
      ['UNCONFIRMED', 'autopilot', 'partial', 'Completion still unconfirmed.', ['autopilot', 'continue']],
      ['LOOP', 'autopilot', 'partial', 'Repeated verification 3.', ['autopilot', 'continue', 'continue', 'continue']],
      ['LIMIT', 'autopilot', 'partial', 'New check 9 passed.', ['autopilot', ...Array(9).fill('continue')]],
      ['BLOCKED', 'autopilot', 'partial', 'Il servizio richiesto non risponde.', []],
      ['QUESTION', 'autopilot', 'completed', 'Risposta alla domanda.', []],
      ['DECISION', 'autopilot', 'completed', 'Priority confirmed.', []],
      ['EDIT', 'read-only', 'completed', /ho individuato il file/i, ['restricted']],
      ['HANDOFF', 'autopilot', 'completed', 'Handoff completed.', ['autopilot', 'continue', 'continue', 'continue', 'continue']],
    ]) {
      const folder = await mkdtemp(path.join(data, 'autopilot-'));
      const attachments = [];
      if (scenario === 'EDIT' && accessMode === 'autopilot') {
        await writeFile(path.join(folder, 'autopilot-can-finish.txt'), '');
        const screenshot = 'autopilot-reference.png';
        const pixel = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jOIoAAAAASUVORK5CYII=';
        await writeFile(path.join(folder, screenshot), Buffer.from(pixel, 'base64'));
        attachments.push(screenshot, path.join(folder, screenshot));
      }
      const { id } = await client.call('create_session', { workspace: folder });
      const handoff = scenario === 'HANDOFF';
      if (handoff) await client.call('set_session_access_mode', { id, mode: accessMode });
      await client.call('send_message', {
        id,
        text: `AUTOPILOT_FIXTURE_${scenario}`,
        options: handoff
          ? { mode: 'claude', accountId: quotaHandoff.id, model: 'sonnet', effort: 'low', accessMode }
          : { mode: 'gpt', model: 'gpt-luna-fixture', effort: 'low', accessMode, attachments },
      });
      if (handoff) {
        for (let i = 0; i < 200 && !(await client.call('__status')).idle; i++) await sleep(100);
        const stopped = (await client.call('get_messages', { id })).at(-1);
        const quota = JSON.parse(stopped.activity.find((a) => a.kind === 'quota-stop').text);
        assert.equal(quota.provider, 'claude');
        assert.equal(quota.accountId, quotaHandoff.id);
        assert.equal(quota.reason, 'paused');
        assert.ok(stopped.activity.some((a) => a.kind === 'quota-reset' && !JSON.parse(a.text).estimated));
        assert.equal((await client.call('provider_health')).find((h) => h.accountId === quotaHandoff.id).state, 'cooldown');
        await client.call('continue_elsewhere', { id, message: stopped.id, options: { mode: 'gpt', accountId: codex.id, model: 'gpt-luna-fixture', effort: 'low' } });
      }
      if (scenario === 'DECISION') {
        let question;
        for (let i = 0; i < 200 && !question; i++) {
          question = (await client.call('pending_questions')).at(-1);
          if (!question) await sleep(100);
        }
        assert(question, 'Autopilot waits for the structured answer');
        await client.call('answer_question', {
          id: question,
          answers: { priority: ['Quality'] },
        });
      }
      for (let i = 0; i < 200 && !(await client.call('__status')).idle; i++) await sleep(100);
      const session = (await client.call('list_sessions', { search: '', offset: 0 })).find(
        (s) => s.id === id,
      );
      assert.equal(session?.status, status, `${scenario} ${accessMode}`);
      const response = (await client.call('get_messages', { id })).at(-1);
      const stop = { INCOMPLETE: 'stalled', UNCONFIRMED: 'stalled', LOOP: 'stalled', LIMIT: 'limit', BLOCKED: 'blocked' }[scenario];
      const stops = response.activity.filter((a) => a.kind === 'autopilot-stopped').map((a) => JSON.parse(a.text).reason);
      assert.deepEqual(stops, stop ? [stop] : [], `${scenario} stop reason`);
      if (stop) assert(!response.activity.some((a) => a.kind === 'error'), `${scenario} is not an error`);
      if (typeof reply === 'string') assert.equal(response.text, reply);
      else assert.match(response.text, reply);
      const attemptsFile = path.join(folder, 'autopilot-attempts.txt');
      if (attempts.length) {
        assert.deepEqual((await readFile(attemptsFile, 'utf8')).trim().split(/\r?\n/), attempts);
      } else {
        await assert.rejects(readFile(attemptsFile), { code: 'ENOENT' });
      }
      const result = path.join(folder, 'autopilot-result.txt');
      if (handoff || (scenario === 'EDIT' && accessMode === 'autopilot')) {
        assert.equal((await readFile(result, 'utf8')).trim(), 'written once');
      } else {
        await assert.rejects(readFile(result), { code: 'ENOENT' });
      }
      if (handoff) {
        for (let step = 1; step < 4; step++) {
          assert.equal((await readFile(path.join(folder, `autopilot-handoff-step-${step}.txt`), 'utf8')).trim(), `step ${step}`);
        }
      }
    }
    const spend = await client.call('create_session', { workspace });
    await client.call('send_message', { id: spend.id, text: 'CLAUDE_SPEND_FIXTURE', options: { ...stopOptions, model: 'opus' } });
    for (let i = 0; i < 100 && !(await client.call('__status')).idle; i++) await sleep(100);
    const spendReply = (await client.call('get_messages', { id: spend.id })).at(-1);
    assert.match(JSON.stringify(spendReply.activity), /could not verify an account quota limit/);
    assert.ok(!spendReply.activity.some((step) => step.kind === 'quota-reset'));
    const afterSpend = await client.call('list_models', { id: quotaHandoff.id, refresh: true });
    assert.ok(!afterSpend.some((model) => model.id === 'opus'));
    assert.ok(!afterSpend.some((model) => model.id === 'claude-opus-5-5'));
    assert.ok(afterSpend.some((model) => model.id === 'sonnet'));
    await client.call('remove_account', { id: quotaHandoff.id });
    const claude = await client.call('add_account', { name: 'Offline Claude', provider: 'claude' });
    const verification = await mkdtemp(path.join(data, 'verify-'));
    await mkdir(path.join(verification, '.lumen'));
    execFileSync('git', ['init', '-q'], { cwd: verification, windowsHide: true });
    await writeFile(path.join(verification, '.lumen', 'diagnostics.json'), '{"servers":[]}');
    await writeFile(path.join(verification, '.lumen', 'checks.json'), JSON.stringify([
      { name: 'Verification probe', command: 'node verification-probe.cjs', automatic: true },
    ]));
    await writeFile(path.join(verification, 'verification-probe.cjs'), `
      const broken = require('node:fs').readFileSync('verification-target.txt', 'utf8').includes('broken');
      if (broken) console.log('error: EVIDENCE_FIXTURE_ERROR');
      console.log('Compiling EVIDENCE_FIXTURE_NOISE\\n'.repeat(3000));
      process.exitCode = broken ? 3 : 0;
    `);
    const settings = await client.call('get_settings');
    await client.call('save_settings', { value: { ...settings, verifyChanges: true } });
    const verificationChat = await client.call('create_session', { workspace: verification });
    await client.call('send_message', {
      id: verificationChat.id,
      text: 'VERIFY_AND_REVIEW_FIXTURE',
      options: { mode: 'claude', accountId: claude.id, model: 'sonnet', effort: 'low', accessMode: 'autopilot', autoReview: true },
    });
    for (let i = 0; i < 200 && !(await client.call('__status')).idle; i++) await sleep(100);
    const verified = (await client.call('get_messages', { id: verificationChat.id })).at(-1);
    const activities = verified.activity.filter((step) => ['validation', 'review'].includes(step.kind));
    assert.deepEqual(activities.map((step) => step.kind === 'validation' ? JSON.parse(step.text).status : step.kind), ['failed', 'passed', 'review']);
    assert.match(activities.at(-1).text, /APPROVED/);
    assert.match(activities[0].text, /EVIDENCE_FIXTURE_ERROR/);
    assert.doesNotMatch(activities[0].text, /EVIDENCE_FIXTURE_NOISE/);
    const captured = verified.activity.find((step) => step.kind === 'verify' && step.detail);
    assert.ok(captured, 'large captured check output should be expandable');
    const capturedText = await client.call('activity_detail', { id: verificationChat.id, message: verified.id, digest: captured.detail.digest });
    assert.match(capturedText, /EVIDENCE_FIXTURE_NOISE/);
    assert.match(capturedText, /Middle of check output omitted at the capture limit/);
    assert.ok(JSON.parse(activities[0].text).detail.length < capturedText.length / 100);
    await client.call('save_settings', { value: settings });
    await client.call('send_message', {
      id: verificationChat.id,
      text: 'VERIFY_HANDOFF_FIXTURE',
      options: { mode: 'gpt', accountId: codex.id, model: 'gpt-luna-fixture', effort: 'low', accessMode: 'read-only' },
    });
    for (let i = 0; i < 200 && !(await client.call('__status')).idle; i++) await sleep(100);
    assert.equal((await client.call('get_messages', { id: verificationChat.id })).at(-1).text, 'VERIFICATION_HANDOFF_OK');
    // Outside Autopilot the project's checks run only with the user's consent: Skip runs nothing.
    await client.call('save_settings', { value: { ...settings, verifyChanges: true } });
    const consentChat = await client.call('create_session', { workspace: verification });
    await client.call('send_message', {
      id: consentChat.id,
      text: 'VERIFY_AND_REVIEW_FIXTURE',
      options: { mode: 'claude', accountId: claude.id, model: 'sonnet', effort: 'low', accessMode: 'file-edits' },
    });
    let checksRequest;
    for (let i = 0; i < 200 && !checksRequest; i++) {
      checksRequest = (await client.call('get_messages', { id: consentChat.id }))
        .flatMap((message) => message.activity)
        .filter((step) => step.kind === 'interaction')
        .map((step) => JSON.parse(step.text))
        .find((asked) => asked.kind === 'project-checks');
      if (!checksRequest) await sleep(100);
    }
    assert.ok(checksRequest, 'File edits should ask before running the project checks');
    assert.deepEqual(checksRequest.checks, ['Verification probe: node verification-probe.cjs (in .)']);
    await client.call('answer_question', { id: checksRequest.id, answers: { checks: ['Skip'] } });
    for (let i = 0; i < 200 && !(await client.call('__status')).idle; i++) await sleep(100);
    const unverified = (await client.call('get_messages', { id: consentChat.id })).at(-1);
    assert.deepEqual(unverified.activity.filter((step) => step.kind === 'validation').map((step) => JSON.parse(step.text).status), ['unavailable']);
    assert.ok(!unverified.activity.some((step) => step.kind === 'verify'), 'a skipped check must not run');
    assert.match(unverified.text, /were not verified/);
    await client.call('save_settings', { value: settings });
    // Auto shows its choice before anything is sent. "Choose another" runs the user's pick, and
    // the next request of the same kind is proposed on that pick; both answers are remembered.
    const confirmFolder = await mkdtemp(path.join(data, 'confirm-'));
    const idle = async () => {
      for (let i = 0; i < 200 && !(await client.call('__status')).idle; i++) await sleep(100);
    };
    const askAuto = async (text) => {
      const chat = await client.call('create_session', { workspace: confirmFolder });
      const plan = await client.call('send_message', { id: chat.id, text, options: { mode: 'auto', effort: '', accessMode: 'read-only' } });
      let request;
      for (let i = 0; i < 200 && !request; i++) {
        request = (await client.call('get_messages', { id: chat.id }))
          .flatMap((message) => message.activity)
          .filter((step) => step.kind === 'interaction')
          .map((step) => JSON.parse(step.text))
          .find((asked) => asked.kind === 'auto-choice');
        if (!request) await sleep(100);
      }
      assert(request, 'Auto asks before sending');
      assert.equal((await client.call('pending_questions')).includes(request.id), true);
      return { chat, plan, request };
    };
    const refactor = 'Refactor the session store module. CONFIRM_FIXTURE';
    const first = await askAuto(refactor);
    assert.deepEqual([first.request.autoChoice.accountId, first.request.autoChoice.model, first.request.autoChoice.personalized], [first.plan.accountId, first.plan.model, false]);
    // A pick the account cannot run is refused and asked again; nothing is sent meanwhile.
    await client.call('answer_question', { id: first.request.id, answers: { choice: ['Choose another'], route: [JSON.stringify({ accountId: claude.id, model: 'not-a-model', effort: '' })] } });
    let refused;
    for (let i = 0; i < 100 && !refused; i++) {
      refused = (await client.call('get_messages', { id: first.chat.id }))
        .flatMap((message) => message.activity)
        .filter((step) => step.kind === 'interaction')
        .map((step) => JSON.parse(step.text))
        .find((asked) => asked.kind === 'auto-choice' && asked.autoChoice.problem);
      if (!refused) await sleep(100);
    }
    assert.match(refused?.autoChoice.problem ?? '', /no longer in this account's official catalog/);
    assert.equal(await client.call('auto_choices_count'), 0);
    await client.call('answer_question', { id: refused.id, answers: { choice: ['Choose another'], route: [JSON.stringify({ accountId: claude.id, model: 'sonnet', effort: 'low' })] } });
    await idle();
    const ran = (await client.call('get_messages', { id: first.chat.id })).at(-1);
    const kept = JSON.parse(ran.activity.find((step) => step.kind === 'auto-choice').text);
    assert.deepEqual([kept.accountId, kept.model, kept.effort, kept.changed], [claude.id, 'sonnet', 'low', true]);
    assert.ok(ran.activity.some((step) => step.kind === 'native'), 'the picked model ran the request');
    assert.equal(await client.call('auto_choices_count'), 1);
    const second = await askAuto(refactor);
    assert.deepEqual([second.plan.accountId, second.plan.model, second.plan.effort], [claude.id, 'sonnet', 'low'], 'Auto proposes what the user picked');
    assert.equal(second.request.autoChoice.personalized, true);
    await client.call('answer_question', { id: second.request.id, answers: { choice: ['Use'], route: [] } });
    await idle();
    assert.equal(await client.call('auto_choices_count'), 2);
    // A short follow-up keeps the confirmed choice without asking again.
    await client.call('send_message', { id: second.chat.id, text: 'Prosegui.', options: { mode: 'auto', effort: '', accessMode: 'read-only' } });
    await idle();
    assert.equal((await client.call('get_messages', { id: second.chat.id })).at(-1).activity.filter((step) => step.kind === 'interaction').length, 0);
    await client.call('reset_auto_choices');
    assert.equal(await client.call('auto_choices_count'), 0);
    // The routing checks below read the plan only: Auto runs without asking.
    await client.call('save_settings', { value: { ...(await client.call('get_settings')), confirmAuto: false } });

    const folder = await mkdtemp(path.join(data, 'router-'));
    const { id } = await client.call('create_session', { workspace: folder });
    const plan = await client.call('send_message', {
      id,
      text: 'Investigate rare divergence across systems with validation of ordering invariants. AUTOPILOT_FIXTURE_QUESTION',
      options: { mode: 'auto', effort: '', accessMode: 'autopilot' },
    });
    assert.equal(plan.model, 'gpt-astra-fixture');
    assert.equal(plan.effort, 'max');
    for (let i = 0; i < 200 && !(await client.call('__status')).idle; i++) await sleep(100);
    const result = (await client.call('get_messages', { id })).at(-1);
    assert.equal(result.text, 'Risposta alla domanda.');
    for (const [autoPolicy, expectedAccount, used] of [
      ['budget', codex.id, [15, 85]],
      ['default', claude.id, [15, 85]],
      ['quality', codex.id, [85, 15]],
    ]) {
      const chat = await client.call('create_session', { workspace: folder });
      await client.call('send_message', {
        id: chat.id,
        text: 'Read the previous project context.',
        options: { mode: 'claude', effort: '', accessMode: 'read-only' },
      });
      for (let i = 0; i < 200 && !(await client.call('__status')).idle; i++) await sleep(100);
      const now = Date.now() - 100;
      await writeFile(path.join(data, 'usage.json'), JSON.stringify(
        [codex, claude].map((account, i) => ({
          accountId: account.id,
          updatedAt: now,
          source: 'fixture',
          windows: [{ usedPercent: used[i], windowMinutes: 300, resetsAt: now + 300 * 60_000 }],
        })),
      ));
      const routed = await client.call('send_message', {
        id: chat.id,
        text: 'Da uno screenshot delle impostazioni, guidami nel trovare la sezione delle notifiche.',
        options: { mode: 'auto', effort: '', accessMode: 'read-only', autoPolicy },
      });
      assert.equal(routed.accountId, expectedAccount, autoPolicy);
      for (let i = 0; i < 200 && !(await client.call('__status')).idle; i++) await sleep(100);
    }
    const origin = await mkdtemp(path.join(data, 'auto-quota-'));
    const project = await client.call('add_workspace', { name: 'Quota project', folder: origin });
    const git = (cwd, ...args) => execFileSync('git', args, { cwd, windowsHide: true, encoding: 'utf8' }).trim();
    git(origin, 'init', '-q', '-b', 'main');
    await writeFile(path.join(origin, 'auto-quota-project.txt'), 'Project marker');
    git(origin, 'add', 'auto-quota-project.txt');
    git(origin, '-c', 'user.name=Lumen Fixture', '-c', 'user.email=lumen@example.invalid', 'commit', '-qm', 'Fixture project');
    const chat = await client.call('create_session', { workspace: origin });
    const session = async () => (await client.call('list_sessions', { search: '', offset: 0 })).find((s) => s.id === chat.id);
    const waitForStatus = async (expected) => {
      for (let i = 0; i < 240; i++) {
        const current = await session();
        if (current?.status === expected) return current;
        await sleep(100);
      }
      assert.equal((await session())?.status, expected);
    };
    await client.call('set_session_access_mode', { id: chat.id, mode: 'autopilot' });
    const routed = await client.call('send_message', {
      id: chat.id,
      text: 'Investigate rare divergence across systems with validation of ordering invariants. Implement the fix. AUTO_QUOTA_RESTART_FIXTURE',
      options: { mode: 'auto', effort: '', accessMode: 'autopilot' },
    });
    assert.equal(routed.accountId, codex.id);
    assert.equal(routed.model, 'gpt-astra-fixture');
    assert.equal(routed.effort, 'max');
    const interrupted = await waitForStatus('error');
    // A large task works in the project folder: only a named branch gets a worktree.
    assert.equal(await client.call('task_worktree_status', { id: chat.id, preview: false }), null);
    assert.equal(interrupted.workspace, project.folder);
    const previous = (await client.call('get_messages', { id: chat.id })).at(-1);
    assert.match(previous.text, /Recorded the first edit/);
    const retry = JSON.parse(previous.activity.find((step) => step.kind === 'quota-reset').text);
    assert.equal(retry.accountId, codex.id);
    assert.equal(retry.model, routed.model);
    assert.equal(retry.effort, routed.effort);
    await client.call('resume_at_reset', { id: chat.id, message: previous.id });
    await waitForStatus('waiting');
    const oldProcess = restarted;
    const exited = new Promise((resolve) => oldProcess.once('exit', resolve));
    oldProcess.kill('SIGKILL');
    await exited;
    restarted = client.start();
    await client.ready();
    const restored = await waitForStatus('waiting');
    assert.ok(Date.now() < retry.at, 'restart must occur before the simulated reset');
    assert.equal(restored.workspace, interrupted.workspace);
    const health = await client.call('provider_health');
    assert.equal(health.find((entry) => entry.accountId === codex.id)?.state, 'cooldown');
    const read = async (folder, name) => (await readFile(path.join(folder, name), 'utf8')).trim();
    assert.equal(await read(restored.workspace, 'quota-attempts.txt'), 'initial');
    const finished = await waitForStatus('completed');
    assert.equal(finished.workspace, restored.workspace);
    checkQuotaReplay = async () => {
      const history = await client.call('get_messages', { id: chat.id });
      assert.equal(history.filter((message) => message.role === 'user').length, 2);
      assert.match(history.find((message) => message.id === previous.id).text, /Recorded the first edit/);
      assert.equal(history.at(-1).text, 'Finished after reset.');
      assert.equal(await read(finished.workspace, 'quota-effect.txt'), 'once');
      assert.deepEqual((await read(finished.workspace, 'quota-attempts.txt')).split(/\r?\n/), ['initial', 'resume']);
    };
    await checkQuotaReplay();
    assert.equal(await read(finished.workspace, 'quota-finished.txt'), 'finished');
    await assert.rejects(read(workspace, 'quota-effect.txt'), { code: 'ENOENT' });

    // A quota stop after observed work offers an equivalent model elsewhere. Choosing it starts a
    // new turn there that reads the recorded work; the Codex edit is not made again.
    const elsewhereOrigin = await mkdtemp(path.join(data, 'quota-elsewhere-'));
    git(elsewhereOrigin, 'init', '-q', '-b', 'main');
    await writeFile(path.join(elsewhereOrigin, 'elsewhere-project.txt'), 'Project marker');
    git(elsewhereOrigin, 'add', 'elsewhere-project.txt');
    git(elsewhereOrigin, '-c', 'user.name=Lumen Fixture', '-c', 'user.email=lumen@example.invalid', 'commit', '-qm', 'Fixture project');
    await client.call('add_workspace', { name: 'Elsewhere project', folder: elsewhereOrigin });
    const elsewhereCodex = await client.call('add_account', { name: 'Elsewhere Codex', provider: 'gpt' });
    const elsewhere = await client.call('create_session', { workspace: elsewhereOrigin });
    const elsewhereStatus = async (expected) => {
      for (let i = 0; i < 240; i++) {
        const current = (await client.call('list_sessions', { search: '', offset: 0 })).find((s) => s.id === elsewhere.id);
        if (current?.status === expected) return current;
        await sleep(100);
      }
      assert.fail(`Expected ${expected}`);
    };
    await client.call('set_session_access_mode', { id: elsewhere.id, mode: 'autopilot' });
    await client.call('send_message', {
      id: elsewhere.id,
      text: 'Make the change. QUOTA_ELSEWHERE_FIXTURE',
      options: { mode: 'gpt', accountId: elsewhereCodex.id, effort: 'high', accessMode: 'autopilot' },
    });
    const stopped = await elsewhereStatus('error');
    const elsewhereReply = (await client.call('get_messages', { id: elsewhere.id })).at(-1);
    const activity = (kind) => {
      const row = elsewhereReply.activity.findLast((step) => step.kind === kind);
      assert(row, `the stopped reply records ${kind}`);
      return JSON.parse(row.text);
    };
    const elsewhereStop = activity('quota-stop');
    assert.equal(elsewhereStop.reason, 'observed');
    assert.equal(elsewhereStop.provider, 'gpt');
    assert.match(elsewhereStop.detail, /try again at 1:18 PM/);
    const elsewhereReset = activity('quota-reset');
    assert.equal(elsewhereReset.estimated, false, 'the stated clock time must not fall back to 15 minutes');
    const stated = new Date(elsewhereReset.at);
    assert.deepEqual([stated.getHours(), stated.getMinutes()], [13, 18], 'the reset is the stated 1:18 PM, local time');
    assert.ok(elsewhereReset.at > Date.now());
    const next = { id: elsewhere.id, message: elsewhereReply.id, options: { mode: 'claude', accountId: claude.id, model: 'sonnet', effort: 'medium' } };
    await assert.rejects(client.call('continue_elsewhere', { ...next, options: { mode: 'gpt', accountId: elsewhereCodex.id, model: 'gpt-fixture', effort: 'low' } }), /cannot take over/);
    // Narrower permissions since the stop: nothing starts.
    await client.call('set_session_access_mode', { id: elsewhere.id, mode: 'read-only' });
    await assert.rejects(client.call('continue_elsewhere', next), /permissions changed/);
    assert.equal((await client.call('get_messages', { id: elsewhere.id })).at(-1).id, elsewhereReply.id);
    await client.call('set_session_access_mode', { id: elsewhere.id, mode: 'autopilot' });
    await client.call('continue_elsewhere', next);
    const continued = await elsewhereStatus('completed');
    assert.equal(await read(continued.workspace, 'elsewhere-effect.txt'), 'once');
    assert.equal(await read(continued.workspace, 'elsewhere-finished.txt'), 'claude');
    const after = await client.call('get_messages', { id: elsewhere.id });
    assert.equal(after.find((m) => m.id === elsewhereReply.id).text, 'Recorded the Codex half.');
    assert.match(after.at(-1).text, /Finished on Claude/);
    assert.equal(stopped.workspace, continued.workspace);
    await assert.rejects(client.call('continue_elsewhere', next), /latest interrupted reply/);
    // Its cooldown would steer the routing checks below.
    await client.call('remove_account', { id: elsewhereCodex.id });

    const secondCodex = await client.call('add_account', { name: 'Second Offline Codex', provider: 'gpt' });
    const secondClaude = await client.call('add_account', { name: 'Second Offline Claude', provider: 'claude' });
    const research = 'Research primary sources and synthesize the trade-offs between routing approaches.';
    const architecture = 'Research primary sources and synthesize the trade-offs between architecture approaches.';
    const week = 3 * 24 * 60;
    // Entries give the remaining quota at five hours and one week, then minutes to weekly reset.
    for (const [name, autoPolicy, prompt, quotas, expected, model, effort] of [
      ['more quota', 'default', research, [[5, 60], [80, 60], [1, 1]], secondCodex, 'gpt-fixture', 'high'],
      ['earlier weekly reset', 'quality', research, [[20, 20], [20, 20, 20], [1, 1]], secondCodex, 'gpt-fixture', 'high'],
      ['more weekly quota', 'budget', research, [[5, 5], [5, 80], [1, 1]], secondCodex, 'gpt-fixture', 'medium'],
      ['quality keeps provider', 'quality', architecture, [[100, 100], [80, 80], [5, 5]], claude, 'opus', 'high'],
      ['budget switches provider', 'budget', architecture, [[100, 100], [80, 80], [5, 5]], codex, 'gpt-fixture', 'medium'],
      ['explicit provider in Budget', 'budget', `Use Claude: ${architecture}`, [[100, 100], [80, 80], [5, 5]], claude, 'opus', 'medium'],
      ['balance two Claude accounts', 'quality', architecture, [[100, 100], [80, 80], [5, 5], [80, 80]], secondClaude, 'opus', 'high'],
      ['equal quota keeps the original account', 'default', research, [[20, 20], [20, 20], [1, 1]], codex, 'gpt-fixture', 'high'],
    ]) {
      const now = Date.now() - 100;
      await writeFile(path.join(data, 'usage.json'), JSON.stringify(
        [codex, secondCodex, claude, secondClaude].map((account, i) => {
          const [short, weekly, weeklyReset = week] = quotas[i] ?? [1, 1];
          return {
            accountId: account.id,
            updatedAt: now,
            source: 'fixture',
            windows: [
              { usedPercent: 100 - short, windowMinutes: 300, resetsAt: now + 300 * 60_000 },
              { usedPercent: 100 - weekly, windowMinutes: 10080, resetsAt: now + weeklyReset * 60_000 },
            ],
          };
        }),
      ));
      const { id } = await client.call('create_session', { workspace: folder });
      const route = await client.call('send_message', {
        id, text: prompt, options: { mode: 'auto', effort: '', accessMode: 'read-only', autoPolicy },
      });
      assert.deepEqual([route.accountId, route.model, route.effort], [expected.id, model, effort], name);
      for (let i = 0; i < 200 && !(await client.call('__status')).idle; i++) await sleep(100);
    }

    // D1: when the only available model is weaker than the task and the preferred account
    // is out of quota, the downgrade needs consent. Autopilot asks interactively: the
    // question names the blocked provider and its reset, and Continue finishes the turn.
    const thirdCodex = await client.call('add_account', { name: 'Third Offline Codex', provider: 'gpt' });
    await writeFile(path.join(data, 'accounts', thirdCodex.id, 'small-catalog-fixture'), '');
    const exhaustedAt = Date.now() - 100;
    await writeFile(path.join(data, 'usage.json'), JSON.stringify(
      [codex, secondCodex, thirdCodex, claude, secondClaude].map((account, i) => ({
        accountId: account.id,
        updatedAt: exhaustedAt,
        source: 'fixture',
        windows: i === 2 ? [
          { usedPercent: 20, windowMinutes: 300, resetsAt: exhaustedAt + 300 * 60_000 },
          { usedPercent: 20, windowMinutes: 10080, resetsAt: exhaustedAt + week * 60_000 },
        ] : [
          { usedPercent: 100, windowMinutes: 300, resetsAt: exhaustedAt + 120 * 60_000 },
          { usedPercent: 100, windowMinutes: 10080, resetsAt: exhaustedAt + 48 * 60 * 60_000 },
        ],
      })),
    ));
    const consent = await client.call('create_session', { workspace: folder });
    const downgraded = await client.call('send_message', {
      id: consent.id,
      text: architecture,
      options: { mode: 'auto', effort: '', accessMode: 'autopilot' },
    });
    assert.deepEqual([downgraded.accountId, downgraded.model], [thirdCodex.id, 'gpt-terra-fixture']);
    let waiting;
    for (let i = 0; i < 200 && !waiting; i++) {
      waiting = (await client.call('pending_questions')).at(-1);
      if (!waiting) await sleep(100);
    }
    assert(waiting, 'the downgrade asks before anything is sent');
    const asked = (await client.call('get_messages', { id: consent.id }))
      .flatMap((message) => message.activity)
      .find((step) => step.kind === 'interaction');
    const question = JSON.parse(asked.text).questions[0].question;
    assert.match(question, /No available model meets this task's retained difficulty\./, question);
    assert.match(question, /The Claude account has a suitable model, but its quota is exhausted and resets in about 2 hours\./, question);
    await client.call('answer_question', { id: waiting, answers: { switch: ['Continue'] } });
    for (let i = 0; i < 200 && !(await client.call('__status')).idle; i++) await sleep(100);
    assert((await client.call('__status')).idle, 'the turn finished on the weaker model after consent');

    // Cursor (explicit, Autopilot only): a notice on stdout does not break the stream, separate
    // messages stay separate, and a CLI that stays open after its result does not hold the turn.
    const cursor = await client.call('add_account', { name: 'Offline Cursor', provider: 'cursor' });
    const cursorChat = await client.call('create_session', { workspace: folder });
    await client.call('set_session_access_mode', { id: cursorChat.id, mode: 'autopilot' });
    const cursorStarted = Date.now();
    await client.call('send_message', { id: cursorChat.id, text: 'CURSOR_MESSY_FIXTURE', options: { mode: 'cursor', accountId: cursor.id, model: 'composer-2.5', effort: '', accessMode: 'autopilot' } });
    for (let i = 0; i < 300 && !(await client.call('__status')).idle; i++) await sleep(100);
    const cursorReply = (await client.call('get_messages', { id: cursorChat.id })).at(-1);
    assert.equal(cursorReply.text.trim(), 'First part.\n\nSecond part.', JSON.stringify(cursorReply.activity.filter((a) => a.kind === 'error')));
    assert.ok(Date.now() - cursorStarted < 25_000, 'the lingering CLI was stopped after its result');

    // OpenCode Go is the emergency chain after Claude and ChatGPT: with every primary
    // account out of quota, Auto runs the curated tier model; a pinned model wins always.
    // The warm service answers empty at first: the catalogue asks again (regression of PR #40).
    await writeFile(path.join(data, 'opencode-cold'), '');
    const opencode = await client.call('add_account', { name: 'Offline OpenCode', provider: 'opencode' });
    const coldModels = await client.call('list_models', { id: opencode.id, workspace: folder });
    assert(
      coldModels.some((model) => model.id === 'opencode-go/deepseek-v4.1-flash'),
      JSON.stringify(coldModels),
    );
    const fixtureRoot = path.join(data, 'native-opencode-fixture');
    assert.ok((await readFile(path.join(fixtureRoot, 'cold-model.txt'), 'utf8')).length >= 3, 'the empty catalogue is read again');
    assert.ok(
      !(await readFile(path.join(fixtureRoot, 'standalone-calls.txt'), 'utf8').catch(() => '')).includes('GET /api/model'),
      'the catalogue uses the warm background service',
    );
    await rm(path.join(data, 'opencode-cold'));
    // The CLI's own stderr reaches the user instead of being discarded.
    await writeFile(path.join(data, 'opencode-stderr'), '');
    const brokenChat = await client.call('create_session', { workspace: folder });
    await assert.rejects(
      client.call('send_message', {
        id: brokenChat.id,
        text: 'OPENCODE_STDERR_FIXTURE',
        options: { mode: 'opencode', accountId: opencode.id, model: null, effort: '', accessMode: 'read-only' },
      }),
      /cannot read credentials/,
    );
    for (let i = 0; i < 200 && !(await client.call('__status')).idle; i++) await sleep(100);
    await rm(path.join(data, 'opencode-stderr'));
    await writeFile(path.join(data, 'usage.json'), JSON.stringify(
      [codex, secondCodex, thirdCodex, claude, secondClaude].map((account) => {
        const at = Date.now() - 100;
        return {
          accountId: account.id,
          updatedAt: at,
          source: 'fixture',
          windows: [
            { usedPercent: 100, windowMinutes: 300, resetsAt: at + 120 * 60_000 },
            { usedPercent: 100, windowMinutes: 10080, resetsAt: at + 48 * 60 * 60_000 },
          ],
        };
      }),
    ));
    const emergency = await client.call('create_session', { workspace: folder });
    const fallback = await client.call('send_message', {
      id: emergency.id,
      text: architecture,
      options: { mode: 'auto', effort: '', accessMode: 'read-only' },
    });
    assert.deepEqual(
      [fallback.accountId, fallback.model],
      [opencode.id, 'opencode-go/qwen4-max'],
      'the tier-two emergency model runs when every primary is exhausted',
    );
    for (let i = 0; i < 200 && !(await client.call('__status')).idle; i++) await sleep(100);
    const emergencyReply = (await client.call('get_messages', { id: emergency.id })).at(-1);
    assert.match(emergencyReply.text, /OPENCODE_FIRST_OK/);
    const appSettings = await client.call('get_settings');
    await client.call('save_settings', {
      value: { ...appSettings, emergencyModels: { opencode: 'opencode-go/deepseek-v4.1-flash' } },
    });
    const pinned = await client.call('create_session', { workspace: folder });
    const pinnedRoute = await client.call('send_message', {
      id: pinned.id,
      text: architecture,
      options: { mode: 'auto', effort: '', accessMode: 'read-only' },
    });
    assert.deepEqual(
      [pinnedRoute.accountId, pinnedRoute.model],
      [opencode.id, 'opencode-go/deepseek-v4.1-flash'],
      'a pinned emergency model is the only one used',
    );
    for (let i = 0; i < 200 && !(await client.call('__status')).idle; i++) await sleep(100);
    // Fresh quota alone must not prevent fallback when all primaries are confirmed signed out.
    await writeFile(path.join(data, 'usage.json'), '[]');
    for (const account of [codex, secondCodex, thirdCodex, claude, secondClaude]) {
      await writeFile(path.join(data, 'accounts', account.id, 'signed-out-fixture'), '');
      // Auto remembers sign-in checks for a few minutes; a status check from Accounts refreshes them.
      await client.call('account_status', { id: account.id });
    }
    const signedOutSession = await client.call('create_session', { workspace: folder });
    const signedOutRoute = await client.call('send_message', {
      id: signedOutSession.id,
      text: architecture,
      options: { mode: 'auto', effort: '', accessMode: 'read-only' },
    });
    assert.equal(signedOutRoute.accountId, opencode.id, 'confirmed logout triggers emergency fallback');
    for (let i = 0; i < 200 && !(await client.call('__status')).idle; i++) await sleep(100);

    // Stop while Auto is still preparing (here a slow sign-in check) cancels the turn: no message
    // is recorded and nothing starts afterwards.
    await rm(path.join(data, 'accounts', claude.id, 'signed-out-fixture'));
    await writeFile(path.join(data, 'accounts', claude.id, 'slow-status-fixture'), '');
    await client.call('account_status', { id: claude.id });
    const preparing = await client.call('create_session', { workspace: folder });
    const pending = client
      .call('send_message', {
        id: preparing.id,
        text: architecture,
        options: { mode: 'auto', effort: '', accessMode: 'read-only' },
      })
      .then(
        () => 'started',
        (error) => String(error),
      );
    try {
      // The preparing turn holds a job: the service stops reporting idle until it ends.
      for (let i = 0; i < 100 && (await client.call('__status')).idle; i++) await sleep(20);
      assert(!(await client.call('__status')).idle, 'the turn is preparing');
      await client.call('cancel_run', { id: preparing.id });
      assert.match(await pending, /Cancelled/, 'Stop during preparation cancels the turn');
      assert.equal((await client.call('get_messages', { id: preparing.id })).length, 0, 'no message is recorded');
      assert((await client.call('__status')).idle, 'nothing runs after a cancelled preparation');
    } finally {
      await rm(path.join(data, 'accounts', claude.id, 'slow-status-fixture'), { force: true });
    }
  }
  await writeFile(
    path.join(workspace, 'package.json'),
    JSON.stringify({ scripts: { test: 'node owned-child.mjs' } }),
  );
  await writeFile(
    path.join(workspace, 'owned-child.mjs'),
    `import {spawn} from 'node:child_process';import{writeFileSync}from'node:fs';const child=spawn(process.execPath,['-e','setInterval(()=>{},1000)'],{stdio:'ignore'});writeFileSync('owned-pids.json',JSON.stringify([process.pid,child.pid]));setInterval(()=>{},1000);`,
  );
  const check = (await client.call('project_checks', { folder: workspace })).find(
    (c) => c.id === 'npm:.:test',
  );
  assert(check, 'owned package test is discovered');
  let commandError;
  const running = client
    .call('run_project_check', {
      folder: workspace,
      id: check.id,
      command: check.command,
      cwd: check.cwd,
    })
    .catch((e) => {
      commandError = e;
    });
  let owned;
  for (let i = 0; i < 100; i++) {
    try {
      owned = JSON.parse(await readFile(path.join(workspace, 'owned-pids.json'), 'utf8'));
      break;
    } catch {
      await sleep(100);
    }
  }
  assert(owned, `owned child started: ${commandError || 'no child identities'}`);
  const unrelated = spawn(process.execPath, ['-e', 'setInterval(()=>{},1000)'], {
    stdio: 'ignore',
    windowsHide: true,
  });
  const alive = (pid) => {
    try {
      process.kill(pid, 0);
      if (
        process.platform !== 'win32' &&
        execFileSync('ps', ['-o', 'stat=', '-p', String(pid)], { encoding: 'utf8' })
          .trim()
          .startsWith('Z')
      )
        return false;
      return true;
    } catch {
      return false;
    }
  };
  try {
    restarted.kill('SIGKILL');
    await running;
    for (let i = 0; i < 100 && owned.some(alive); i++) await sleep(50);
    assert(
      owned.every((p) => !alive(p)),
      'service crash must clean owned descendants',
    );
    assert(alive(unrelated.pid), 'unrelated process is preserved');
  } finally {
    unrelated.kill();
  }
  const recovered = client.start();
  await client.ready();
  if (checkQuotaReplay) {
    assert.equal((await client.call('__status')).idle, true);
    await checkQuotaReplay();
  }
  if (process.platform === 'win32') {
    // Interoperability: one session crosses Claude, Codex and OpenCode. The shared context is
    // the same modulo declared per-provider fields, the graph server is offered at every step,
    // and LUMEN.md is never rewritten by the adapter.
    const interopData = await mkdtemp(path.join(data, 'interop-'));
    const interopWorkspace = path.join(interopData, 'workspace');
    await mkdir(interopWorkspace);
    const memory = path.join(interopWorkspace, 'LUMEN.md');
    const memoryText = '- shared marker: interop-memory\n';
    await writeFile(memory, memoryText);
    const contextLog = path.join(interopData, 'context.jsonl');
    const interop = await daemonClient(interopData, undefined, {
      env: { LUMEN_FIXTURE_CONTEXT_LOG: contextLog },
    });
    const interopDaemon = interop.start();
    let interopErr = '';
    interopDaemon.stderr.on('data', (chunk) => {
      interopErr += chunk;
    });
    try {
      await interop.ready();
      const interopClaude = await interop.call('add_account', {
        name: 'Interop Claude',
        provider: 'claude',
      });
      const interopCodex = await interop.call('add_account', {
        name: 'Interop Codex',
        provider: 'gpt',
      });
      const interopOpenCode = await interop.call('add_account', {
        name: 'Interop OpenCode',
        provider: 'opencode',
      });
      const chat = await interop.call('create_session', { workspace: interopWorkspace });
      const turns = [
        [interopClaude, 'sonnet', 'INTEROP_CLAUDE_ONE'],
        [interopCodex, 'gpt-luna-fixture', 'INTEROP_CODEX_TWO'],
        [interopOpenCode, 'opencode-go/deepseek-v4.1-flash', 'INTEROP_OPENCODE_THREE'],
      ];
      for (const [account, model, text] of turns) {
        await interop.call('send_message', {
          id: chat.id,
          text,
          options: {
            mode: account.provider,
            accountId: account.id,
            model,
            effort: 'low',
            accessMode: 'autopilot',
            autoReview: false,
          },
        });
        for (let i = 0; i < 200 && !(await interop.call('__status')).idle; i++) await sleep(50);
        assert.equal((await interop.call('__status')).idle, true, `${account.provider} turn is idle`);
        const reply = (await interop.call('get_messages', { id: chat.id })).at(-1);
        assert(
          reply?.role === 'assistant' && !reply.activity.some((a) => a.kind === 'error'),
          `${account.provider} turn produced a reply: ${interopErr.slice(-1000)}`,
        );
      }
      const finalReply = (await interop.call('get_messages', { id: chat.id })).at(-1);
      const usageActivity = finalReply?.activity?.find((a) => a.kind === 'usage');
      assert.equal(
        usageActivity ? JSON.parse(usageActivity.text).latest : null,
        1234,
        'OpenCode usage_update reaches the turn activity',
      );
      const records = (await readFile(contextLog, 'utf8'))
        .split('\n')
        .filter(Boolean)
        .map((line) => {
          try {
            return JSON.parse(line.replace(/^\uFEFF/, ''));
          } catch {
            return null;
          }
        })
        .filter(Boolean);
      const claudePrompt = records.find((r) => r.provider === 'claude' && r.kind === 'prompt');
      const codexPrompt = records.find((r) => r.provider === 'gpt' && r.kind === 'prompt');
      const opencodePrompt = records.find((r) => r.provider === 'opencode' && r.kind === 'prompt');
      const opencodeMcp = records.find((r) => r.provider === 'opencode' && r.kind === 'mcp');
      const codexArgs = await readFile(`${contextLog}.args`, 'utf8').catch(() => '');
      const claudeMcp = await readFile(`${contextLog}.mcp`, 'utf8').catch(() => '');
      const graph = (text) => (String(text ?? '').match(/<lumen-graph>[\s\S]*?<\/lumen-graph>/) ?? [''])[0];
      assert(claudePrompt, 'Claude prompt was captured');
      assert(codexPrompt, 'Codex prompt was captured');
      assert(opencodePrompt, 'OpenCode prompt was captured');
      assert.match(claudePrompt.prompt, /<lumen-graph>/, 'Claude receives the graph instructions');
      assert.match(codexPrompt.prompt, /<lumen-graph>/, 'Codex receives the graph instructions');
      assert.equal(
        graph(claudePrompt.prompt),
        graph(codexPrompt.prompt),
        'the shared graph block is identical across Claude and Codex',
      );
      // turns.rs deliberately strips <lumen-graph> for Ollama/OpenCode/Cursor/Droid. OpenCode
      // still receives the lumen_graph MCP server. WP1 measured the hint and kept the strip.
      assert.doesNotMatch(opencodePrompt.prompt, /<lumen-graph>/, 'OpenCode prompt hint is stripped');
      assert.match(claudeMcp, /lumen_graph/, 'Claude declares lumen_graph');
      assert.match(codexArgs, /mcp_servers\.lumen_graph/, 'Codex declares lumen_graph');
      assert(
        opencodeMcp?.servers?.includes('lumen_graph') ||
          opencodePrompt.servers?.includes('lumen_graph'),
        'OpenCode declares lumen_graph',
      );
      assert.match(codexPrompt.prompt, /INTEROP_CLAUDE_ONE/, 'the Codex turn carries the shared history');
      assert.match(opencodePrompt.prompt, /INTEROP_CODEX_TWO/, 'the OpenCode turn carries the shared history');
      assert.equal(await readFile(memory, 'utf8'), memoryText, 'LUMEN.md is never rewritten by an adapter');
    } finally {
      await interop.call('__shutdown').catch(() => {});
      await Promise.race([
        new Promise((resolve) =>
          interopDaemon.exitCode !== null ? resolve() : interopDaemon.once('exit', resolve),
        ),
        sleep(5000),
      ]);
      if (interopDaemon.exitCode === null) interopDaemon.kill();
    }
    // Antigravity fixture: official metadata catalog (only Gemini models survive filtering),
    // a read-only print turn, a quota stop that keeps partial text, and Stop ending the CLI
    // and its owned child without losing the already streamed reply.
    {
      const agyFolder = await mkdtemp(path.join(data, 'antigravity-'));
      const agy = await client.call('add_account', { name: 'Offline Antigravity', provider: 'antigravity' });
      const models = await client.call('list_models', { id: agy.id, refresh: true });
      assert.deepEqual(
        models.map((m) => [m.id, m.name, m.efforts, m.isDefault]),
        [['gemini-3.8-flash-low', 'Gemini Flash', ['low', 'high'], true]],
        'Antigravity catalog keeps only Gemini models and their reasoning levels',
      );
      const agyOptions = { mode: 'antigravity', accountId: agy.id, model: 'gemini-3.8-flash-low', effort: 'low', accessMode: 'read-only', autoReview: false };
      const idle = async () => {
        for (let i = 0; i < 200; i++) {
          if ((await client.call('__status')).idle) return;
          await sleep(50);
        }
        assert.fail('Antigravity turn did not finish');
      };
      const turn = await client.call('create_session', { workspace: agyFolder });
      await client.call('send_message', { id: turn.id, text: 'ANTIGRAVITY_TURN_FIXTURE', options: agyOptions });
      await idle();
      const reply = (await client.call('get_messages', { id: turn.id })).at(-1);
      assert.equal(reply.text.trim(), 'GOOGLE_REPLY_OK');
      assert(!reply.activity.some((a) => a.kind === 'error'), JSON.stringify(reply.activity.filter((a) => a.kind === 'error')));
      assert(reply.activity.some((a) => a.kind === 'usage' && JSON.parse(a.text).latest === 42000), 'Antigravity reports observed input tokens');
      assert(reply.activity.some((a) => a.kind === 'native' && JSON.parse(a.text).session === 'offline-agy'), 'Antigravity records its native conversation');
      const quota = await client.call('create_session', { workspace: agyFolder });
      await client.call('send_message', { id: quota.id, text: 'AG_CORPUS_QUOTA please', options: agyOptions });
      await idle();
      const stopped = (await client.call('get_messages', { id: quota.id })).at(-1);
      assert.equal(stopped.text.trim(), 'Partial Antigravity work retained');
      const quotaStop = JSON.parse(stopped.activity.find((a) => a.kind === 'quota-stop').text);
      assert.equal(quotaStop.provider, 'antigravity');
      assert.equal(quotaStop.reason, 'observed');
      assert.equal(quotaStop.detail, 'Quota exhausted. Try again in 1 second.');
      assert(stopped.activity.some((a) => a.kind === 'quota-reset' && !JSON.parse(a.text).estimated), 'Antigravity reset time is read from the error');
      assert(stopped.activity.some((a) => a.kind === 'adapter-error' && JSON.parse(a.text).category === 'quota'), 'Antigravity classifies the quota error');
      const slow = await client.call('create_session', { workspace: agyFolder });
      await client.call('send_message', { id: slow.id, text: 'AG_CORPUS_SLOW please', options: agyOptions });
      let partial;
      for (let i = 0; i < 100; i++) {
        partial = (await client.call('get_messages', { id: slow.id })).at(-1);
        if (partial?.text.includes('Partial Antigravity work retained') && existsSync(path.join(agyFolder, 'agy-owned-pids.json'))) break;
        await sleep(100);
      }
      assert(partial?.text.includes('Partial Antigravity work retained'), 'Antigravity partial text reaches the store before Stop');
      await client.call('cancel_run', { id: slow.id });
      await idle();
      const cancelled = (await client.call('get_messages', { id: slow.id })).at(-1);
      assert.equal(cancelled.text.trim(), 'Partial Antigravity work retained');
      assert.equal((await client.call('list_sessions', { search: '', offset: 0 })).find((s) => s.id === slow.id)?.status, 'interrupted');
      assert(existsSync(path.join(agyFolder, 'agy-owned-pids.json')), 'Antigravity writes the owned PID record');
      const owned = JSON.parse(await readFile(path.join(agyFolder, 'agy-owned-pids.json'), 'utf8'));
      for (let i = 0; i < 100 && owned.some((pid) => { try { process.kill(pid, 0); return true; } catch { return false; } }); i++) await sleep(50);
      for (const pid of owned) assert.throws(() => process.kill(pid, 0), { code: 'ESRCH' }, `Antigravity owned child ${pid} ended with Stop`);
    }
  }
  await client.call('__shutdown');
  await new Promise((resolve) =>
    recovered.exitCode !== null ? resolve() : recovered.once('exit', resolve),
  );
  await new Promise((resolve) =>
    restarted.exitCode !== null || restarted.signalCode !== null
      ? resolve()
      : restarted.once('exit', resolve),
  );
  console.log(
    JSON.stringify(
      {
        passed: true,
        checks: [
          'headless startup',
          'build/protocol authentication',
          'typed argument boundary',
          'single owner',
          'abrupt connection probes',
          'concurrent commands',
          'lost reply and concurrent duplicate command replay without repeated effects',
          'command payload binding and receipt persistence across restart',
          'event subscription',
          'connected update refusal, except the updating shell\'s own connection',
          'drain and restart preserving data',
          ...(process.platform === 'win32' ? [
            'Claude -> Codex -> OpenCode interoperability: shared history, graph server at every step, LUMEN.md untouched',
            'Codex Autopilot resumes while work advances, stops repeated checks or after 10 attempts as partial work, and waits for answers',
            'Claude and Codex deny child requests and wait for the parent result',
            'Stop terminates owned children and a follow-up preserves the existing effect',
            'Compact verification evidence survives repair, independent review and account handoff; outside Autopilot the checks wait for consent',
            'Auto shows its choice before sending, runs the model picked instead and proposes it next time',
            'Auto selects a sufficient model from another catalog',
            'Auto resumes the same model, effort and project folder after quota and a daemon crash without replay',
            'A quota stop states the provider reset time and continues on an equivalent model elsewhere without replay',
            'Auto falls back to the OpenCode Go emergency model only when every Claude and ChatGPT account is out of quota',
            'Antigravity catalog, read-only turn, quota stop and Stop with owned children work through the offline fixture',
          ] : []),
          'hard crash cleans owned descendants and preserves unrelated processes',
        ],
      },
      null,
      2,
    ),
  );
} finally {
  stream?.io.destroy();
  await client.call('__shutdown').catch(() => {});
  for (const child of started) if (child.exitCode === null) child.kill();
  await rm(data, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 }).catch((error) => console.error(`Could not remove ${data}: ${error.message}`));
}
