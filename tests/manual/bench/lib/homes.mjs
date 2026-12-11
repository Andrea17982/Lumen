// Benchmark sign-ins. A benchmark never copies the credentials of Lumen's own accounts:
// Claude Code and Codex rotate their refresh token on renewal, so a copy that renews revokes
// the original and signs the owner out of Lumen. Each provider uses a dedicated bench home,
// signed in once by the owner with the official CLI, and every cell uses it in place.
import { readFile, realpath, rm, writeFile } from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { pathExists } from './exec.mjs';

const CREDENTIAL = { claude: '.credentials.json', codex: 'auth.json' };
// Files that would change the agent's behaviour between cells: the bench home holds a sign-in only.
const UNCLEAN = {
  claude: ['settings.json', 'settings.local.json', 'CLAUDE.md'],
  codex: ['config.toml', 'AGENTS.md'],
};
const SIGN_IN = {
  claude: (dir) => `$env:CLAUDE_CONFIG_DIR="${dir}"; claude auth login`,
  codex: (dir) => `$env:CODEX_HOME="${dir}"; codex login`,
};

export function benchHomes() {
  return process.env.LUMEN_BENCH_HOMES ?? path.join(process.env.LOCALAPPDATA ?? os.homedir(), 'lumen-bench', 'homes');
}

function inside(child, parent) {
  const relative = path.relative(parent.toLowerCase(), child.toLowerCase());
  return relative === '' || (!relative.startsWith('..') && !path.isAbsolute(relative));
}

/** The dedicated home of a provider that keeps rotating credentials in a file. */
export async function benchHome(provider) {
  const explicit = process.env[`LUMEN_BENCH_${provider.toUpperCase()}_HOME`];
  const dir = explicit ?? path.join(benchHomes(), provider);
  if (!process.env.APPDATA) throw new Error('APPDATA is unavailable; cannot tell a bench home from a live Lumen account.');
  if (!(await pathExists(path.join(dir, CREDENTIAL[provider])))) {
    throw new Error(
      `No ${provider} bench sign-in in ${dir}. Sign in once in PowerShell, outside Lumen:\n  ${SIGN_IN[provider](dir)}`,
    );
  }
  // Real paths: a junction or a short (8.3) name must not lead back into Lumen's own accounts.
  const real = await realpath(dir);
  const lumen = path.join(process.env.APPDATA, 'io.github.andrea17982.lumen');
  const live = (await pathExists(lumen)) ? await realpath(lumen) : path.resolve(lumen);
  if (inside(real, live)) {
    throw new Error(`${dir} is inside Lumen's data folder. Benchmarks use a dedicated bench home, never Lumen's own sign-in.`);
  }
  for (const name of UNCLEAN[provider]) {
    if (name === 'config.toml' && (await onlyHookTrust(path.join(real, name)))) continue;
    if (await pathExists(path.join(real, name))) {
      throw new Error(`${path.join(real, name)} would change the agent between cells. The bench home holds only the sign-in.`);
    }
  }
  return real;
}

/**
 * Removes what a Lumen cell itself leaves in the bench home: Lumen mirrors the user's global
 * instructions there (AGENTS.md, CLAUDE.md) and Codex records the project's trust in
 * config.toml. Both are rewritten the same way by the next cell, so they are cleared before it
 * instead of failing the clean-home check. The sign-in stays.
 */
export async function tidyBenchHome(provider) {
  if (!rotatesCredentials(provider)) return;
  const explicit = process.env[`LUMEN_BENCH_${provider.toUpperCase()}_HOME`];
  const dir = explicit ?? path.join(benchHomes(), provider);
  for (const name of UNCLEAN[provider]) {
    const file = path.join(dir, name);
    if (name === 'config.toml' && (await pathExists(file))) {
      // The owner's trust in the bench's hook (`/hooks`) is kept; everything else goes.
      const kept = hookTrustSections(await readFile(file, 'utf8'));
      if (kept) {
        await writeFile(file, kept, 'utf8');
        continue;
      }
    }
    await rm(file, { force: true });
  }
}

// Codex keeps hook trust in config.toml as `[hooks.state…]` tables. They only record which
// hook definitions the owner reviewed; they enable nothing by themselves.
function hookTrustSections(text) {
  const sections = text.split(/\r?\n(?=\[)/);
  const kept = sections.filter((section) => section.startsWith('[hooks.state'));
  return kept.length ? `${kept.join('\n').trim()}\n` : '';
}

async function onlyHookTrust(file) {
  if (!(await pathExists(file))) return false;
  const text = await readFile(file, 'utf8');
  return hookTrustSections(text) === `${text.trim()}\n`;
}

export function rotatesCredentials(provider) {
  return provider in CREDENTIAL;
}

/** Removes the credential copies that campaigns made before bench homes existed. */
export async function removeLegacyCopies(campaignDir) {
  for (const name of ['claude-native', 'codex-native']) {
    await rm(path.join(campaignDir, 'homes', name), { force: true, recursive: true });
  }
}
