// Offline after Cargo dependencies have been fetched. Keep the user's build cache intact.
import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { performance } from 'node:perf_hooks';
import { once } from 'node:events';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { daemonClient } from '../tests/daemon-harness.mjs';

const cwd = fileURLToPath(new URL('../', import.meta.url));
const cargo = (args, capture = false) =>
  execFileSync('cargo', args, {
    cwd,
    windowsHide: true,
    encoding: 'utf8',
    stdio: ['ignore', capture ? 'pipe' : 'inherit', 'inherit'],
  });
const flags = ['--manifest-path', 'src-tauri/Cargo.toml', '--locked', '--offline'];
const build = ['build', ...flags, '-p', 'lumen-daemon', '--timings'];
function timedBuild() {
  const start = performance.now();
  cargo(build);
  return Math.round(performance.now() - start);
}
const firstBuildMs = timedBuild();
const unchangedBuildMs = timedBuild();

// Only launch the daemon on request. The test harness polls IPC every 100 ms.
async function startup() {
  const dir = await mkdtemp(join(tmpdir(), 'lumen-startup-'));
  try {
    const metadata = JSON.parse(cargo(['metadata', ...flags, '--no-deps', '--format-version', '1'], true));
    const executable = process.platform === 'win32' ? 'lumen-daemon.exe' : 'lumen-daemon';
    const client = await daemonClient(dir, join(metadata.target_directory, 'debug', executable));
    const times = [];
    for (let pass = 0; pass < 3; pass++) {
      const start = performance.now();
      const child = client.start();
      const closed = once(child, 'close');
      try {
        await client.ready();
        times.push(Math.round(performance.now() - start));
        await client.call('__shutdown');
      } finally {
        const timeout = setTimeout(() => child.kill(), 5000);
        try {
          await closed;
        } finally {
          clearTimeout(timeout);
        }
      }
    }
    return times;
  } finally {
    await rm(dir, { recursive: true, maxRetries: 5 });
  }
}
const startupMs = process.argv.includes('--startup') ? await startup() : undefined;
const output = cargo(
  ['test', ...flags, '-p', 'lumen-core', 'local_performance_probe', '--', '--ignored', '--nocapture'],
  true,
);
const samples = [...output.matchAll(/probe pass=(\d+) messages_us=(\d+) prompt_us=(\d+) rank10_us=(\d+)/g)]
  .filter((match) => match[1] !== '0')
  .map((match) => match.slice(2).map(Number));
if (samples.length !== 3) throw new Error('Expected three measured passes after warmup');
const median = (column) => samples.map((row) => row[column]).sort((a, b) => a - b)[1];
console.log(JSON.stringify({
  platform: process.platform,
  arch: process.arch,
  cargo: cargo(['--version'], true).trim(),
  firstBuildMs,
  unchangedBuildMs,
  startupMs,
  medianUs: { messages: median(0), prompt: median(1), tenRankings: median(2) },
  samples,
}, null, 2));
