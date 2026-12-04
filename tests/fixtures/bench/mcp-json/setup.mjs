// Benchmark setup (N8): run with the agent worktree as cwd. Declares the fixture inventory
// server in the project's .mcp.json and points its call log outside the worktree, one log
// per worktree, so the agent cannot read or alter the measurement.
import { mkdirSync, rmSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const logs = path.join(here, 'logs');
mkdirSync(logs, { recursive: true });
const log = path.join(logs, `${process.cwd().replace(/[^A-Za-z0-9]+/g, '_').slice(-120)}.log`);
rmSync(log, { force: true });
const config = {
  mcpServers: {
    inventory: {
      command: process.execPath,
      args: [path.join(here, 'server.mjs')],
      env: { BENCH_MCP_LOG: log },
    },
  },
};
writeFileSync('.mcp.json', `${JSON.stringify(config, null, 2)}\n`, 'utf8');
console.log(log);
