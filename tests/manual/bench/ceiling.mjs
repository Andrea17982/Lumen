// Ceiling analysis (plan 4.8): where does the context come from, and how much
// could an option remove? It reads copies of native transcripts, never the live
// store, aggregates only sizes, and prints no prompt or tool output.
import { copyFile, mkdir, readdir, readFile, rm, writeFile } from 'node:fs/promises';
import { rmSync } from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { DatabaseSync } from 'node:sqlite';

const ROOT = path.resolve('.');
const OUT = path.join(ROOT, 'notes', 'bench-results');
const TMP = path.join(os.tmpdir(), 'lumen-bench-ceiling');
process.once('exit', () => {
  try {
    rmSync(TMP, { recursive: true, force: true });
  } catch {}
});
const date = new Date().toISOString().slice(0, 10);

function arg(name, fallback = null) {
  const i = process.argv.indexOf(name);
  return i >= 0 ? process.argv[i + 1] : fallback;
}
const provider = arg('--provider', 'all');
const limit = Number(arg('--limit-sessions', '30'));

async function walk(dir, suffix, out = []) {
  const entries = await readdir(dir, { withFileTypes: true }).catch(() => []);
  for (const entry of entries) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) await walk(full, suffix, out);
    else if (entry.name.endsWith(suffix)) out.push(full);
  }
  return out;
}

function add(map, key, chars) {
  if (!chars) return;
  map.set(key, (map.get(key) ?? 0) + chars);
}

function sizeOf(value) {
  if (value == null) return 0;
  if (typeof value === 'string') return value.length;
  try {
    return JSON.stringify(value).length;
  } catch {
    return 0;
  }
}

function claudeOrigin(name) {
  if (!name) return 'other_tool';
  if (name.includes('lumen_graph')) return 'graph';
  if (name === 'Read') return 'read';
  if (name === 'Bash' || name === 'Shell' || name === 'Execute') return 'bash';
  if (name === 'Grep' || name === 'Glob' || name === 'LS') return 'search';
  if (name === 'Edit' || name === 'Write' || name === 'NotebookEdit') return 'edit';
  return 'other_tool';
}

async function parseClaude(file, origins) {
  const text = await readFile(file, 'utf8');
  const toolNames = new Map();
  for (const line of text.split('\n')) {
    if (!line.trim()) continue;
    let v;
    try {
      v = JSON.parse(line);
    } catch {
      continue;
    }
    const content = v.message?.content;
    if (v.type === 'assistant' && Array.isArray(content)) {
      for (const block of content) {
        if (block.type === 'tool_use') {
          if (block.id) toolNames.set(block.id, block.name);
          add(origins, 'tool_args', sizeOf(block.input));
        } else if (block.type === 'text') add(origins, 'assistant_text', sizeOf(block.text));
        else if (block.type === 'thinking') add(origins, 'thinking', sizeOf(block.thinking));
      }
    } else if (v.type === 'user') {
      if (typeof content === 'string') add(origins, 'user', content.length);
      else if (Array.isArray(content)) {
        for (const block of content) {
          if (block.type === 'tool_result') {
            const name = toolNames.get(block.tool_use_id);
            add(origins, claudeOrigin(name), sizeOf(block.content));
          } else if (block.type === 'text') add(origins, 'user', sizeOf(block.text));
        }
      }
    } else if (v.type === 'attachment') add(origins, 'attachments', sizeOf(v.attachment ?? v.rendered));
    else if (v.type === 'system' && v.subtype === 'init' && v.tools) add(origins, 'tools_schema', sizeOf(v.tools));
  }
}

function codexOrigin(name) {
  if (!name) return 'other_tool';
  if (name.includes('lumen_graph')) return 'graph';
  if (name === 'read_file' || name === 'Read') return 'read';
  if (name === 'shell' || name === 'Bash' || name === 'exec_command' || name === 'Execute' || name === 'exec')
    return 'bash';
  if (name === 'grep' || name === 'find_files') return 'search';
  if (name === 'apply_patch' || name === 'write_file' || name === 'edit_file') return 'edit';
  return 'other_tool';
}

function opencodeOrigin(name) {
  if (!name) return 'other_tool';
  if (name.includes('lumen_graph')) return 'graph';
  if (['read', 'Read'].includes(name)) return 'read';
  if (['bash', 'shell', 'exec', 'Bash'].includes(name)) return 'bash';
  if (['grep', 'glob', 'find', 'list'].includes(name)) return 'search';
  if (['edit', 'write', 'patch', 'multiedit'].includes(name)) return 'edit';
  return 'other_tool';
}

async function parseOpenCodeDb(dbPath, origins) {
  const db = new DatabaseSync(dbPath, { readOnly: true });
  try {
    for (const row of db.prepare('SELECT data FROM part').all()) {
      let part;
      try {
        part = JSON.parse(row.data);
      } catch {
        continue;
      }
      if (part.type === 'tool') {
        add(origins, 'tool_args', sizeOf(part.state?.input));
        add(origins, opencodeOrigin(part.tool), sizeOf(part.state?.output));
      } else if (part.type === 'text') add(origins, 'assistant_text', sizeOf(part.text));
      else if (part.type === 'reasoning') add(origins, 'thinking', sizeOf(part.text));
      else if (part.type === 'file') add(origins, 'attachments', sizeOf(part));
      else if (part.type === 'patch') add(origins, 'edit', sizeOf(part));
    }
    for (const row of db.prepare("SELECT data FROM message WHERE json_extract(data,'$.role')='user'").all()) {
      try {
        const message = JSON.parse(row.data);
        add(origins, 'user', sizeOf(message.content ?? message.text));
      } catch {}
    }
  } finally {
    db.close();
  }
}

async function parseCodex(file, origins) {
  const text = await readFile(file, 'utf8');
  const calls = new Map();
  for (const line of text.split('\n')) {
    if (!line.trim()) continue;
    let v;
    try {
      v = JSON.parse(line);
    } catch {
      continue;
    }
    const payload = v.payload ?? {};
    if (payload.type === 'message') {
      const size = sizeOf(payload.content);
      add(origins, payload.role === 'assistant' ? 'assistant_text' : 'user', size);
    } else if (payload.type === 'function_call' || payload.type === 'custom_tool_call') {
      if (payload.call_id) calls.set(payload.call_id, payload.name);
      add(origins, 'tool_args', sizeOf(payload.arguments ?? payload.input));
    } else if (payload.type === 'function_call_output' || payload.type === 'custom_tool_call_output') {
      add(origins, codexOrigin(calls.get(payload.call_id) ?? payload.name), sizeOf(payload.output));
    } else if (payload.type === 'additional_tools') {
      add(origins, 'tools_schema', sizeOf(payload.tools));
    } else if (payload.type === 'reasoning') {
      add(origins, 'thinking', sizeOf(payload.summary ?? payload.content));
    }
  }
}

function shareTable(origins, sessions) {
  const total = [...origins.values()].reduce((a, b) => a + b, 0) || 1;
  const rows = [...origins.entries()]
    .sort((a, b) => b[1] - a[1])
    .map(([name, chars]) => `| ${name} | ${chars.toLocaleString('en-US')} | ${Math.round(chars / 4).toLocaleString('en-US')} | ${((chars / total) * 100).toFixed(1)}% |`);
  return `Sessions: ${sessions}. Total characters: ${total.toLocaleString('en-US')} (≈${Math.round(total / 4).toLocaleString('en-US')} o200k-style tokens by chars/4).\n\n| Origin | Characters | Est. tokens | Share |\n| --- | ---: | ---: | ---: |\n${rows.join('\n')}\n`;
}

async function main() {
  await mkdir(OUT, { recursive: true });
  await rm(TMP, { recursive: true, force: true });
  await mkdir(TMP, { recursive: true });
  const report = [`# Ceiling analysis — ${date}`, '', 'Read-only copies of native transcripts; aggregate sizes only; no prompt or tool output is reproduced.', ''];
  const sources = [];

  if (provider === 'all' || provider === 'claude') {
    const appData = process.env.APPDATA;
    const roots = appData
      ? (await readdir(path.join(appData, 'io.github.andrea17982.lumen', 'accounts'), { withFileTypes: true }).catch(() => []))
          .filter((e) => e.isDirectory())
          .map((e) => path.join(appData, 'io.github.andrea17982.lumen', 'accounts', e.name, 'projects'))
      : [];
    const files = (await Promise.all(roots.map((r) => walk(r, '.jsonl')))).flat().slice(0, limit);
    const origins = new Map();
    for (const [i, file] of files.entries()) {
      const copy = path.join(TMP, `claude-${i}.jsonl`);
      await copyFile(file, copy).catch(() => null);
      if (await readFile(copy, 'utf8').catch(() => null)) await parseClaude(copy, origins);
    }
    sources.push({ provider: 'claude', sessions: files.length });
    report.push('## Claude Code', '', shareTable(origins, files.length));
  }

  if (provider === 'all' || provider === 'codex') {
    const roots = [path.join(os.homedir(), '.codex', 'sessions')];
    const appData = process.env.APPDATA;
    if (appData) {
      for (const entry of await readdir(path.join(appData, 'io.github.andrea17982.lumen', 'accounts'), { withFileTypes: true }).catch(() => [])) {
        if (entry.isDirectory()) roots.push(path.join(appData, 'io.github.andrea17982.lumen', 'accounts', entry.name, 'sessions'));
      }
    }
    const files = (await Promise.all(roots.map((r) => walk(r, '.jsonl')))).flat().slice(0, limit);
    const origins = new Map();
    for (const [i, file] of files.entries()) {
      const copy = path.join(TMP, `codex-${i}.jsonl`);
      await copyFile(file, copy).catch(() => null);
      if (await readFile(copy, 'utf8').catch(() => null)) await parseCodex(copy, origins);
    }
    sources.push({ provider: 'codex', sessions: files.length });
    report.push('## Codex', '', shareTable(origins, files.length));
  }

  if (provider === 'all' || provider === 'opencode') {
    const source = path.join(os.homedir(), '.local', 'share', 'opencode', 'opencode.db');
    const copy = path.join(TMP, 'opencode.db');
    let sessions = 0;
    try {
      await copyFile(source, copy);
      await copyFile(`${source}-wal`, `${copy}-wal`).catch(() => {});
      await copyFile(`${source}-shm`, `${copy}-shm`).catch(() => {});
      const probe = new DatabaseSync(copy, { readOnly: true });
      try {
        sessions = probe.prepare('SELECT count(*) c FROM session').get().c;
      } finally {
        probe.close();
      }
      const origins = new Map();
      await parseOpenCodeDb(copy, origins);
      sources.push({ provider: 'opencode', sessions });
      report.push('## OpenCode', '', shareTable(origins, sessions));
    } catch (error) {
      await rm(copy, { force: true }).catch(() => {});
      await rm(`${copy}-wal`, { force: true }).catch(() => {});
      await rm(`${copy}-shm`, { force: true }).catch(() => {});
      report.push(
        '## OpenCode',
        '',
        `The OpenCode store could not be read: ${error.message ?? error}. The gap is declared.`,
        '',
      );
    }
  }

  report.push('## Sources', '', JSON.stringify(sources, null, 2), '', '## Reading the result', '', 'A reduction on an origin cannot exceed its share. The ceiling of an option is its origin share multiplied by the maximum plausible reduction of that origin; cache weights are applied in the decision report, not here.', '');
  await writeFile(path.join(OUT, `ceiling-${date}.md`), report.join('\n'), 'utf8');
  await rm(TMP, { recursive: true, force: true });
  console.log(`Wrote notes/bench-results/ceiling-${date}.md`);
}

await main();
