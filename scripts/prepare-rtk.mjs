// Bundles the pinned RTK OSS edition (Apache-2.0) that compacts Claude Code's shell output in
// Autopilot. Same contract as prepare-moli.mjs: a pinned archive digest, a verified binary, and
// nothing downloaded when the installed copy already matches. Platforms without a published
// OSS build get no RTK; Lumen then runs commands unchanged.
import { createHash } from 'node:crypto';
import { createReadStream } from 'node:fs';
import { chmod, copyFile, mkdir, readFile, readdir, rm, writeFile } from 'node:fs/promises';
import { execFileSync } from 'node:child_process';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const manifest = JSON.parse(await readFile(path.join(root, 'src-tauri/rtk-release.json'), 'utf8'));

async function hash(file) {
  const digest = createHash('sha256');
  for await (const chunk of createReadStream(file)) digest.update(chunk);
  return digest.digest('hex');
}

async function find(dir, name) {
  for (const entry of await readdir(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isFile() && entry.name === name) return full;
    if (entry.isDirectory()) {
      const nested = await find(full, name);
      if (nested) return nested;
    }
  }
  return null;
}

// The bundle always declares this folder, so it exists even without a build for this host.
await mkdir(path.join(root, 'src-tauri/resources/rtk'), { recursive: true });
const targets = process.platform === 'darwin' ? ['darwin-arm64', 'darwin-x64'] : [`${process.platform}-${process.arch}`];
for (const target of targets) {
  const asset = manifest.assets[target];
  if (!asset) {
    console.log(`No RTK OSS build for ${target}: shell output stays uncompacted there.`);
    continue;
  }
  const binary = target.startsWith('win32') ? 'rtk.exe' : 'rtk';
  const destination = path.join(root, 'src-tauri/resources/rtk', target);
  try {
    const installed = JSON.parse(await readFile(path.join(destination, 'verified.json'), 'utf8'));
    if (
      installed.version === manifest.version &&
      installed.archiveSha256 === asset[1] &&
      installed.binarySha256 === (await hash(path.join(destination, binary)))
    ) continue;
  } catch {
    // Acquire the pinned artifact.
  }
  const cache = path.join(root, '.rtk-cache', manifest.version, target);
  await mkdir(cache, { recursive: true });
  const archive = path.join(cache, asset[0]);
  let valid = false;
  try {
    valid = (await hash(archive)) === asset[1];
  } catch {}
  if (!valid) {
    const response = await fetch(`https://github.com/rtk-ai/rtk/releases/download/v${manifest.version}/${asset[0]}`, {
      signal: AbortSignal.timeout(300_000),
    });
    if (!response.ok) throw Error(`RTK download failed: HTTP ${response.status}`);
    await writeFile(archive, Buffer.from(await response.arrayBuffer()));
  }
  if ((await hash(archive)) !== asset[1]) throw Error(`RTK archive digest mismatch: ${target}`);
  const extracted = path.join(cache, 'extracted');
  await rm(extracted, { recursive: true, force: true });
  await mkdir(extracted, { recursive: true });
  // Windows ships bsdtar, which reads zip.
  if (process.platform === 'win32') {
    execFileSync(path.join(process.env.SystemRoot || 'C:\\Windows', 'System32', 'tar.exe'), ['-xf', archive, '-C', extracted], { windowsHide: true, stdio: 'pipe' });
  } else {
    execFileSync('tar', ['-xzf', archive, '-C', extracted], { stdio: 'pipe' });
  }
  const executable = await find(extracted, binary);
  if (!executable) throw Error('RTK executable missing from verified archive');
  await mkdir(destination, { recursive: true });
  await copyFile(executable, path.join(destination, binary));
  if (process.platform !== 'win32') await chmod(path.join(destination, binary), 0o755);
  await writeFile(
    path.join(destination, 'verified.json'),
    JSON.stringify({ version: manifest.version, archiveSha256: asset[1], binarySha256: await hash(path.join(destination, binary)) }, null, 2),
  );
  console.log(`Bundled verified RTK ${manifest.version} (${target})`);
}
