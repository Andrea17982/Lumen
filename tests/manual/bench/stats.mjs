// Descriptive aggregation for a campaign. Paired bootstrap is added once a
// campaign has at least three repetitions per decisive cell; screening runs are
// deliberately reported as descriptive only.
import { readFile, writeFile } from 'node:fs/promises';
import path from 'node:path';
import { campaignNotes } from './lib/state.mjs';

function parseJsonl(text) {
  return text
    .split('\n')
    .filter(Boolean)
    .map((line) => {
      try {
        return JSON.parse(line);
      } catch {
        return null;
      }
    })
    .filter(Boolean);
}

function group(rows, key) {
  const out = new Map();
  for (const row of rows) {
    const value = key(row);
    const list = out.get(value) ?? [];
    list.push(row);
    out.set(value, list);
  }
  return out;
}

function summarize(rows) {
  const n = rows.length;
  const ok = rows.filter((r) => r.success).length;
  const sum = (pick) => rows.reduce((total, row) => total + (Number(pick(row)) || 0), 0);
  return {
    runs: n,
    success: n ? ok / n : 0,
    successPoints: n ? (ok / n) * 100 : 0,
    inputUncached: sum((r) => r.tokens?.input_uncached),
    cacheRead: sum((r) => r.tokens?.cache_read),
    cacheWrite: sum((r) => r.tokens?.cache_write),
    output: sum((r) => r.tokens?.output),
    roundTrips: sum((r) => r.round_trips),
    graphCalls: sum((r) => r.graph_calls),
    wallMs: sum((r) => r.wall_ms),
    usageMissing: rows.filter((r) => !r.tokens).length,
  };
}

function table(title, rows, keyName) {
  const lines = [`## ${title}`, '', `| ${keyName} | Runs | Success | Usage missing | Input uncached | Cache read | Cache write | Output | Round trips | Graph calls |`, '| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |'];
  for (const [name, list] of [...rows.entries()].sort(([a], [b]) => a.localeCompare(b))) {
    const s = summarize(list);
    lines.push(
      `| ${name} | ${s.runs} | ${s.successPoints.toFixed(1)}% | ${s.usageMissing} | ${s.inputUncached} | ${s.cacheRead} | ${s.cacheWrite} | ${s.output} | ${s.roundTrips} | ${s.graphCalls} |`,
    );
  }
  return `${lines.join('\n')}\n`;
}

const campaign = process.argv[2] ?? 'wp0';
const file = path.join(campaignNotes(campaign), 'runs.jsonl');
const rows = parseJsonl(await readFile(file, 'utf8').catch(() => ''));
if (!rows.length) {
  console.error(`No runs in ${file}`);
  process.exit(1);
}
const output = [
  `# Stats — ${campaign}`,
  '',
  `Runs: ${rows.length}. Screening (fewer than 3 repetitions) is descriptive and cannot decide an option.`,
  '',
  table('Per provider and arm', group(rows, (r) => `${r.provider}/${r.arm}`), 'Provider/arm'),
  table('Per task', group(rows, (r) => r.task), 'Task'),
  table('Per model and effort', group(rows, (r) => `${r.model}/${r.effort || 'default'}`), 'Model/effort'),
].join('\n');
await writeFile(path.join(campaignNotes(campaign), 'STATS.md'), output, 'utf8');
console.log(output);
