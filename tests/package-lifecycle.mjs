// Installed-package lifecycle check for the real release installers. No source build:
// install the package, launch the installed shell (which starts its bundled service), run a
// fixture conversation in a task worktree, close and reopen the shell, reinstall the package
// over the previous install (upgrade mechanics) and reopen again. The persisted conversation,
// worktree and single recorded effect must survive each step.
//
// Usage: node tests/package-lifecycle.mjs <release-dir>
// Refuses to run when the default Lumen data folder already exists, so a developer's data is
// never touched. CI runners are clean. Linux needs a display (xvfb-run + dbus-run-session).
import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { cpSync, existsSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { mkdtemp } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { daemonClient, sleep } from './daemon-harness.mjs';

const release = path.resolve(process.argv[2] ?? 'release');
assert(existsSync(release), `missing release directory ${release}`);
const platform = process.platform;
const exe = platform === 'win32' ? '.exe' : '';
const dataId = 'io.github.andrea17982.lumen';
const tmp = await mkdtemp(path.join(tmpdir(), 'lumen-package-'));
let shell;
let daemonPid = null;
let installed = false;
let cleanup = [];

function run(command, args, options = {}) {
  const result = spawnSync(command, args, { encoding: 'utf8', timeout: 300_000, windowsHide: true, ...options });
  if (result.error) throw result.error;
  if (result.status !== 0) {
    throw new Error(`${command} ${args.join(' ')} exited ${result.status}\n${result.stdout ?? ''}\n${result.stderr ?? ''}`);
  }
  return result;
}
function file(prefix, suffix) {
  const matches = readdirSync(release).filter((name) => name.startsWith(prefix) && name.endsWith(suffix));
  assert(matches.length >= 1, `no ${prefix}*${suffix} in ${release}`);
  return path.join(release, matches.sort().at(-1));
}
async function until(what, check, timeout = 90_000, interval = 200) {
  const started = Date.now();
  for (;;) {
    const value = await check();
    if (value) return value;
    if (Date.now() - started > timeout) throw new Error(`Timed out waiting for ${what}`);
    await sleep(interval);
  }
}
const exists = (p) => {
  try {
    readFileSync(p);
    return true;
  } catch {
    return false;
  }
};

// Data folder the release shell and service use by default (same on every OS: data_dir/id).
const home = platform === 'win32' ? process.env.APPDATA : platform === 'darwin' ? path.join(process.env.HOME, 'Library', 'Application Support') : process.env.XDG_DATA_HOME || path.join(process.env.HOME, '.local', 'share');
const data = path.join(home, dataId);
if (existsSync(data)) {
  console.error(`Refusing to run: ${data} already exists. Use a clean environment or move it away first.`);
  process.exit(2);
}

async function stopShell() {
  if (!shell) return;
  const child = shell;
  shell = undefined;
  if (child.exitCode === null && child.signalCode === null) {
    child.kill();
    await Promise.race([new Promise((resolve) => child.once('exit', resolve)), sleep(5000)]);
    if (child.exitCode === null && child.signalCode === null) child.kill('SIGKILL');
  }
}
async function launchShell(shellExe) {
  let stderr = '';
  shell = spawn(shellExe, [], {
    stdio: ['ignore', 'ignore', 'pipe'],
    env: {
      ...process.env,
      PATH: [path.resolve('tests/fixtures/cli'), process.env.PATH].join(path.delimiter),
      RUST_BACKTRACE: '1',
      ...(platform === 'linux' ? { WEBKIT_DISABLE_COMPOSITING_MODE: '1', WEBKIT_DISABLE_DMABUF_RENDERER: '1' } : {}),
    },
  });
  shell.stderr.on('data', (chunk) => {
    stderr = (stderr + chunk).slice(-4000);
  });
  shell.once('exit', (code, signal) => {
    if (shell) stderr += `\nShell exited early: ${code ?? signal}`;
  });
  // The shell creates its data folder only once Tauri has started; wait for it before asking
  // daemonClient to resolve the folder (and report an early exit instead of hanging).
  const started = Date.now();
  while (!existsSync(data)) {
    if (shell.exitCode !== null || shell.signalCode !== null) {
      throw new Error(`installed shell exited before creating ${data} (${shell.exitCode ?? shell.signalCode})${stderr ? `:\n${stderr}` : ''}`);
    }
    if (Date.now() - started > 60_000) throw new Error(`installed shell did not create ${data} within 60s${stderr ? `:\n${stderr}` : ''}`);
    await sleep(200);
  }
  const client = await daemonClient(data, daemonExe, { useFixtures: true });
  let ready = false;
  for (let i = 0; i < 300 && !ready; i++) {
    try {
      await client.call('__status');
      ready = true;
    } catch {
      if (shell.exitCode !== null || shell.signalCode !== null) break;
      await sleep(200);
    }
  }
  assert(ready, `installed shell did not start its bundled service${stderr ? `:\n${stderr}` : ''}`);
  assert(shell.exitCode === null && shell.signalCode === null, `installed shell is not running${stderr ? `:\n${stderr}` : ''}`);
  return client;
}
async function stopShellAndService(client) {
  await stopShell();
  const status = await client.call('__status').catch(() => null);
  if (status?.pid) {
    await client.call('__shutdown').catch(() => {});
    await until('service shutdown', () => {
      try {
        process.kill(status.pid, 0);
        return false;
      } catch {
        return true;
      }
    }, 20_000);
  }
}
async function waitIdle(client) {
  await until('idle service', async () => (await client.call('__status')).idle, 60_000, 100);
}
async function turn(client, chatId, text, options, expected) {
  await client.call('send_message', { id: chatId, text, options });
  try {
    await until(`reply containing ${expected}`, async () => {
      const messages = await client.call('get_messages', { id: chatId });
      const last = messages.at(-1);
      return last?.role === 'assistant' && last.text.includes(expected);
    }, 60_000, 150);
  } catch (error) {
    const last = await client.call('get_messages', { id: chatId }).then((m) => m.at(-1)).catch(() => null);
    const activity = last?.activity
      ?.filter((a) => a.kind === 'error' || a.kind === 'adapter-error' || a.kind === 'quota-stop')
      .map((a) => `${a.kind}: ${a.text}`)
      .join('; ');
    throw new Error(`${error.message}; last reply text=${JSON.stringify(last?.text)}; ${activity ?? 'no activity'}`);
  }
  await waitIdle(client);
  return (await client.call('get_messages', { id: chatId })).at(-1);
}

let daemonExe;
try {
  console.log(JSON.stringify({ platform, release }));
  // 1. Install the real package into an isolated location where the format allows it.
  let shellExe;
  if (platform === 'win32') {
    const setup = file('Lumen_', '-setup.exe');
    const dir = path.join(tmp, 'installed');
    const result = spawnSync(setup, ['/S', `/D=${dir}`], { encoding: 'utf8', timeout: 300_000, windowsHide: true });
    if (result.error) throw result.error;
    assert.equal(result.status, 0, `installer exited ${result.status}\n${result.stderr}`);
    installed = true;
    shellExe = path.join(dir, `Lumen${exe}`);
    daemonExe = path.join(dir, `lumen-daemon${exe}`);
    if (!existsSync(shellExe)) {
      // Some NSIS builds ignore /D during silent install: in a clean environment only (CI),
      // fall back to the per-user location and remove it afterwards.
      const fallback = path.join(process.env.LOCALAPPDATA, 'Lumen');
      assert(!existsSync(fallback), `installer did not use /D=${dir} and ${fallback} already exists; refusing to touch it`);
      shellExe = path.join(fallback, `Lumen${exe}`);
      daemonExe = path.join(fallback, `lumen-daemon${exe}`);
      cleanup.push({ kind: 'win-uninstall', dir: fallback });
    } else {
      cleanup.push({ kind: 'rm', path: dir });
    }
    assert(existsSync(shellExe), `installed shell not found at ${shellExe}`);
    assert(existsSync(daemonExe), `installed service not found at ${daemonExe}`);
  } else if (platform === 'darwin') {
    const dmg = file('Lumen_', '.dmg');
    const mount = path.join(tmp, 'mnt');
    mkdirSync(mount, { recursive: true });
    run('hdiutil', ['attach', '-nobrowse', '-readonly', '-mountpoint', mount, dmg]);
    const apps = path.join(tmp, 'Applications');
    mkdirSync(apps, { recursive: true });
    const app = path.join(apps, 'Lumen.app');
    // ditto preserves the bundle's symlinks, permissions and code signature.
    run('ditto', [path.join(mount, 'Lumen.app'), app]);
    console.log(JSON.stringify({ app, contents: readdirSync(path.join(app, 'Contents')), resources: existsSync(path.join(app, 'Contents', 'Resources')), resMoli: existsSync(path.join(app, 'Contents', 'Resources', 'resources', 'moli')) }));
    run('hdiutil', ['detach', mount]);
    installed = true;
    shellExe = path.join(app, 'Contents', 'MacOS', 'Lumen');
    daemonExe = path.join(app, 'Contents', 'MacOS', 'lumen-daemon');
    cleanup.push({ kind: 'rm', path: app });
  } else {
    const deb = file('Lumen_', '.deb');
    run('sudo', ['apt-get', 'install', '-y', '--reinstall', deb]);
    installed = true;
    shellExe = '/usr/bin/Lumen';
    daemonExe = '/usr/bin/lumen-daemon';
    const pkg = run('dpkg-deb', ['-f', deb, 'Package']).stdout.trim();
    if (pkg) cleanup.push({ kind: 'linux-remove', pkg });
  }
  assert(existsSync(shellExe), `missing installed shell ${shellExe}`);
  assert(existsSync(daemonExe), `missing installed service ${daemonExe}`);

  // 2. Launch, seed a project and run one fixture turn in a task worktree.
  const workspace = path.join(tmp, 'workspace');
  mkdirSync(workspace, { recursive: true });
  writeFileSync(path.join(workspace, 'README.md'), '# Packaged lifecycle fixture\n');
  const git = (...args) => run('git', ['-c', 'user.name=Lumen Lifecycle', '-c', 'user.email=lifecycle@example.invalid', ...args], { cwd: workspace });
  git('init', '-q', '-b', 'main');
  git('add', 'README.md');
  git('commit', '-qm', 'Fixture');
  git('branch', 'feat-packaged');

  let client = await launchShell(shellExe);
  await client.call('onboarding_state', { action: 'skipSetup' });
  const settings = await client.call('get_settings');
  await client.call('save_settings', { value: { ...settings, confirmAuto: false } });
  await client.call('add_workspace', { name: 'Packaged fixture', folder: workspace });
  const account = await client.call('add_account', { name: 'Packaged fixture', provider: 'claude' });
  const chat = await client.call('create_session', { workspace });
  const options = { mode: 'claude', accountId: account.id, model: 'sonnet', effort: 'low', accessMode: 'autopilot', autoReview: false };
  // Only Auto turns naming an existing branch get a task worktree; the follow-up resumes it.
  const first = await turn(client, chat.id, 'DAEMON_TURN_FIXTURE on branch feat-packaged', { ...options, mode: 'auto' }, 'DAEMON_PARTIAL');
  assert(!first.activity.some((a) => a.kind === 'error'), JSON.stringify(first.activity.filter((a) => a.kind === 'error')));
  const task = await client.call('task_worktree_status', { id: chat.id, preview: false });
  assert(task?.path && task.path !== workspace, 'the packaged app runs the turn in a task worktree');
  assert.equal(readFileSync(path.join(task.path, 'daemon-effect.txt'), 'utf8').trim(), 'once');
  const firstPid = (await client.call('__status')).pid;
  console.log(JSON.stringify({ step: 'installed-and-first-turn', shell: shellExe, worktree: task.path }));

  // 3. Close the window and reopen the installed app: same service, same conversation and
  // worktree, partial work not duplicated, a follow-up still finds the single effect.
  await stopShell();
  assert.equal((await client.call('__status')).pid, firstPid, 'the service outlives the window');
  client = await launchShell(shellExe);
  assert.equal((await client.call('__status')).pid, firstPid, 'reopening connects to the existing service');
  const restoredMessages = await client.call('get_messages', { id: chat.id });
  assert.equal(restoredMessages.filter((m) => m.text.includes('DAEMON_PARTIAL')).length, 1, 'partial reply is kept once after reopen');
  assert.equal((await client.call('list_sessions', { search: '', offset: 0 })).find((s) => s.id === chat.id)?.id, chat.id);
  assert.equal((await client.call('task_worktree_status', { id: chat.id, preview: false })).path, task.path);
  const resumed = await turn(client, chat.id, 'DAEMON_RESUME_FIXTURE', options, 'DAEMON_RESUMED');
  assert(!resumed.activity.some((a) => a.kind === 'error'), JSON.stringify(resumed.activity.filter((a) => a.kind === 'error')));
  assert.equal(readFileSync(path.join(task.path, 'daemon-effect.txt'), 'utf8').trim(), 'once', 'no effect is replayed after reopen');
  console.log(JSON.stringify({ step: 'reopened', pid: firstPid }));

  // 4. Install the same package over the previous install (upgrade mechanics), reopen and
  // verify the database, transcript and worktree survived.
  await stopShellAndService(client);
  if (platform === 'win32') {
    const setup = file('Lumen_', '-setup.exe');
    const result = spawnSync(setup, ['/S', `/D=${path.dirname(shellExe)}`], { encoding: 'utf8', timeout: 300_000, windowsHide: true });
    assert.equal(result.status, 0, `reinstall exited ${result.status}\n${result.stderr}`);
  } else if (platform === 'darwin') {
    const dmg = file('Lumen_', '.dmg');
    const mount = path.join(tmp, 'mnt');
    mkdirSync(mount, { recursive: true });
    run('hdiutil', ['attach', '-nobrowse', '-readonly', '-mountpoint', mount, dmg]);
    const app = path.join(tmp, 'Applications', 'Lumen.app');
    rmSync(app, { recursive: true, force: true });
    run('ditto', [path.join(mount, 'Lumen.app'), app]);
    run('hdiutil', ['detach', mount]);
  } else {
    const deb = file('Lumen_', '.deb');
    run('sudo', ['apt-get', 'install', '-y', '--reinstall', deb]);
  }
  client = await launchShell(shellExe);
  const upgraded = await client.call('get_messages', { id: chat.id });
  assert(upgraded.some((m) => m.text.includes('DAEMON_RESUMED')), 'conversation survives reinstall');
  assert(upgraded.filter((m) => m.text.includes('DAEMON_PARTIAL')).length === 1, 'transcript is not duplicated by reinstall');
  assert.equal((await client.call('task_worktree_status', { id: chat.id, preview: false })).path, task.path);
  assert.equal(readFileSync(path.join(task.path, 'daemon-effect.txt'), 'utf8').trim(), 'once');
  assert.equal((await client.call('list_workspaces')).length >= 1, true);
  console.log(JSON.stringify({ step: 'upgraded-and-reopened', pid: (await client.call('__status')).pid }));
  await stopShellAndService(client);
  client = undefined;
  console.log(JSON.stringify({ passed: true, checks: ['install', 'first fixture turn in task worktree', 'reopen shell keeps service and state', 'reinstall/upgrade preserves conversation and worktree', 'no replay'] }, null, 2));
} catch (error) {
  console.error(error);
  if (existsSync(data)) {
    for (const name of ['service.log']) {
      const log = path.join(data, name);
      if (existsSync(log)) console.error(`--- ${name} ---\n${readFileSync(log, 'utf8').slice(-3000)}`);
    }
  }
  process.exitCode = 1;
} finally {
  await stopShell();
  try {
    // Service may still be running from a failed launch: stop it through its own CLI.
    if (existsSync(data) && daemonExe && existsSync(daemonExe)) {
      try {
        const client = await daemonClient(data, daemonExe, { useFixtures: true });
        const status = await client.call('__status');
        daemonPid = status.pid;
        await client.call('__shutdown');
        await until('final service shutdown', () => {
          try {
            process.kill(daemonPid, 0);
            return false;
          } catch {
            return true;
          }
        }, 10_000).catch(() => {});
      } catch {}
    }
  } finally {
    for (const action of cleanup.reverse()) {
      try {
        if (action.kind === 'rm') rmSync(action.path, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
        if (action.kind === 'linux-remove') run('sudo', ['apt-get', 'remove', '-y', action.pkg]);
        if (action.kind === 'win-uninstall') rmSync(action.dir, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
      } catch (e) {
        console.error(`cleanup ${action.kind} failed: ${e.message}`);
      }
    }
    try {
      rmSync(data, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
      rmSync(tmp, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
    } catch (e) {
      console.error(`cleanup failed: ${e.message}`);
    }
  }
}
