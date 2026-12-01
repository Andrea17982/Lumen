// Removes benchmark clones, worktrees, copied homes and copied data dirs.
// It never touches builds/latest, the live Lumen data dir, or notes/bench-results.
import { rm } from 'node:fs/promises';
import path from 'node:path';
import { campaignResults } from './lib/state.mjs';

const ROOT = path.resolve('.');
const campaign = process.argv[2] ?? 'wp0';
for (const target of [
  path.join(ROOT, 'test-results', 'bench-repos'),
  path.join(ROOT, 'test-results', 'bench-worktrees'),
  campaignResults(campaign),
]) {
  await rm(target, { recursive: true, force: true });
  console.log(`removed ${target}`);
}
console.log('Notes, state, runs.jsonl and reports were kept.');
