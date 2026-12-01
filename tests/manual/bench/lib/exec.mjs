// Process, repository and worktree helpers for the manual benchmark.
import { spawn } from 'node:child_process';
import { cp, mkdir, readFile, rm, stat } from 'node:fs/promises';
import path from 'node:path';

const MAX_CAPTURE = 8 * 1024 * 1024;
const BASE_ENV = [
  'PATH',
  'Path',
  'SystemRoot',
  'SYSTEMROOT',
  'SystemDrive',
  'ComSpec',
  'PATHEXT',
  'WINDIR',
  'TEMP',
  'TMP',
  'TMPDIR',
  'USERPROFILE',
  'HOMEDRIVE',
  'HOMEPATH',
  'HOME',
  'APPDATA',
  'LOCALAPPDATA',
  'PROGRAMDATA',
  'PROGRAMFILES',
  'PROGRAMFILES(X86)',
  'NUMBER_OF_PROCESSORS',
  'PROCESSOR_ARCHITECTURE',
  'USERNAME',
  'USERDOMAIN',
  'LANG',
  'LC_ALL',
  'TERM',
  'XDG_CONFIG_HOME',
  'XDG_DATA_HOME',
  'XDG_CACHE_HOME',
  'CARGO_HOME',
  'RUSTUP_HOME',
];

/** A deliberately small environment for agents and build tools: no tokens from the shell. */
export function baseEnv(extra = {}) {
  const env = {};
  for (const key of BASE_ENV) {
    if (process.env[key] !== undefined) env[key] = process.env[key];
  }
  return { ...env, ...extra };
}

export async function runCommand(file, args, options = {}) {
  const {
    cwd = process.cwd(),
    env = process.env,
    timeoutMs = 900_000,
    maxCapture = MAX_CAPTURE,
    input,
    shell = false,
  } = options;
  const started = Date.now();
  const child = spawn(file, args, {
    cwd,
    env,
    windowsHide: true,
    detached: process.platform !== 'win32',
    shell,
    stdio: [input === undefined ? 'ignore' : 'pipe', 'pipe', 'pipe'],
  });
  if (input !== undefined) {
    child.stdin.on('error', () => {});
    child.stdin.end(String(input));
  }
  const out = [];
  const err = [];
  let outBytes = 0;
  let errBytes = 0;
  const collect = (target, chunk, field) => {
    if (field === 'stdout') {
      if (outBytes >= maxCapture) return;
      out.push(chunk);
      outBytes += chunk.length;
    } else {
      if (errBytes >= maxCapture) return;
      err.push(chunk);
      errBytes += chunk.length;
    }
  };
  child.stdout.on('data', (chunk) => collect(out, chunk, 'stdout'));
  child.stderr.on('data', (chunk) => collect(err, chunk, 'stderr'));

  let timedOut = false;
  const timer = setTimeout(async () => {
    timedOut = true;
    await killTree(child);
  }, timeoutMs);

  const code = await new Promise((resolve, reject) => {
    child.once('error', reject);
    child.once('exit', (value, signal) => resolve({ value, signal }));
  }).catch((error) => ({ value: -1, signal: null, error }));
  clearTimeout(timer);

  return {
    code: code.value ?? -1,
    signal: code.signal ?? null,
    timedOut,
    durationMs: Date.now() - started,
    stdout: Buffer.concat(out).toString('utf8'),
    stderr: Buffer.concat(err).toString('utf8'),
    error: code.error ? String(code.error) : undefined,
  };
}

export async function killTree(child) {
  if (!child?.pid) return;
  if (process.platform === 'win32') {
    await runCommand('taskkill.exe', ['/pid', String(child.pid), '/T', '/F'], {
      timeoutMs: 10_000,
      cwd: process.cwd(),
    }).catch(() => {});
  } else {
    try {
      process.kill(-child.pid, 'SIGKILL');
    } catch {
      try {
        child.kill('SIGKILL');
      } catch {}
    }
  }
}

export async function git(cwd, args, options = {}) {
  const r = await runCommand('git', args, { cwd, timeoutMs: 120_000, ...options });
  if (r.code !== 0) {
    throw new Error(`git ${args.join(' ')} failed (${r.code}): ${r.stderr.slice(0, 2000)}`);
  }
  return r;
}

export async function pathExists(target) {
  try {
    await stat(target);
    return true;
  } catch {
    return false;
  }
}

export async function ensureRepo(entry, root) {
  const dir = entry.local ? path.resolve('.') : path.join(root, entry.id);
  if (!entry.local) {
    if (!(await pathExists(path.join(dir, '.git')))) {
      await mkdir(root, { recursive: true });
      await git(root, ['clone', '--no-checkout', entry.url, dir]);
    }
    await git(dir, ['fetch', '--depth', '1', 'origin', entry.sha]).catch(async () => {
      await git(dir, ['fetch', 'origin']);
    });
  }
  if (!entry.local) await git(dir, ['checkout', '--detach', entry.sha]);
  return dir;
}

export async function killProcessesUsing(target) {
  if (process.platform === 'win32') {
    const escaped = String(target).replace(/'/g, "''");
    const script = `Get-CimInstance Win32_Process | Where-Object { $_.CommandLine -like '*${escaped}*' } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }`;
    await runCommand('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command', script], {
      timeoutMs: 30_000,
    }).catch(() => {});
  } else {
    await runCommand('pkill', ['-f', String(target)], { timeoutMs: 10_000 }).catch(() => {});
  }
}

export async function prepareWorktree({ repoDir, sha, target }) {
  await killProcessesUsing(target);
  await rm(target, { force: true, recursive: true });
  await mkdir(path.dirname(target), { recursive: true });
  await git(repoDir, ['worktree', 'prune']).catch(() => {});
  await git(repoDir, ['worktree', 'add', '--detach', '--force', target, sha]);
  return target;
}

export async function resetWorktree(dir, sha) {
  await git(dir, ['reset', '--hard', sha]);
  await git(dir, ['clean', '-fd']);
}

export async function removeWorktree(repoDir, target) {
  await killProcessesUsing(target);
  await git(repoDir, ['worktree', 'remove', '--force', target]).catch(() => {});
  await rm(target, { force: true, recursive: true });
}

export async function copyTree(source, target, options = {}) {
  await rm(target, { force: true, recursive: true });
  await mkdir(path.dirname(target), { recursive: true });
  await cp(source, target, {
    recursive: true,
    force: true,
    filter: options.filter,
  });
}

export async function readText(file, fallback = '') {
  try {
    return await readFile(file, 'utf8');
  } catch {
    return fallback;
  }
}

export function countLines(text) {
  return String(text ?? '').split('\n').length;
}
