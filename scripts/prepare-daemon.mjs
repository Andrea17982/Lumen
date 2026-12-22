import { execFileSync } from 'node:child_process';
import { copyFileSync, mkdirSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('../', import.meta.url));
const host = execFileSync('rustc', ['-vV'], { encoding: 'utf8', windowsHide: true })
  .match(/^host: (.+)$/m)[1]
  .trim();
const target = process.env.TAURI_ENV_TARGET_TRIPLE || host;
const debug = process.argv.includes('--debug') || process.env.TAURI_ENV_DEBUG === 'true';
const profile = debug ? 'debug' : process.argv.includes('--local-release') ? 'local-release' : 'release';
const targetDir = path.resolve(root, process.env.CARGO_TARGET_DIR || 'src-tauri/target');
const extension = target.includes('windows') ? '.exe' : '';
const args = ['build', '--manifest-path', 'src-tauri/Cargo.toml', '-p', 'lumen-daemon', '--locked'];
if (!debug) args.push('--profile', profile);
if (target !== host) args.push('--target', target);
execFileSync('cargo', args, { cwd: root, stdio: 'inherit', windowsHide: true });
mkdirSync(path.join(root, 'src-tauri/binaries'), { recursive: true });
const output = path.join(root, 'src-tauri/binaries', `lumen-daemon-${target}${extension}`);
copyFileSync(path.join(targetDir, target === host ? '' : target, profile, `lumen-daemon${extension}`), output);
console.log(`Prepared ${profile} service: ${output}`);
