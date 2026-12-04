// Benchmark fixture (N8): a stdio MCP server whose export tool returns a large JSON text
// result (about 350 KB) with a partial-failure signal at the end. The data is generated from a
// fixed seed, so the hidden answers are stable. No dependencies; never used by product code.
//
// BENCH_MCP_LOG, when set, receives one JSON line per tool call: tool name, argument keys and
// result size. It never records result content.
import { appendFileSync } from 'node:fs';
import { createInterface } from 'node:readline';

const WAREHOUSES = ['MI-1', 'MI-2', 'RM-1', 'TO-1', 'VR-3', 'NA-2'];
const STATUS = ['active', 'active', 'active', 'backorder', 'discontinued'];
const WORDS = ['bolt', 'valve', 'gasket', 'bracket', 'sensor', 'relay', 'hinge', 'clamp', 'spring', 'fuse'];
const SIZES = ['M4', 'M6', 'M8', 'S', 'L', 'XL', '12V', '24V'];

function random(seed) {
  return () => {
    seed = (seed + 0x6d2b79f5) | 0;
    let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

export function inventory() {
  const next = random(20261204);
  const pick = (list) => list[Math.floor(next() * list.length)];
  const items = [];
  for (let i = 0; i < 2400; i++) {
    items.push({
      sku: `SKU-${String(10000 + Math.floor(next() * 89999)).padStart(5, '0')}-${i}`,
      name: `${pick(WORDS)} ${pick(SIZES)}`,
      warehouse: pick(WAREHOUSES),
      qty: Math.floor(next() * 990),
      unit_price: Math.round(next() * 50000) / 100,
      status: pick(STATUS),
      updated: `2026-11-${String(1 + Math.floor(next() * 28)).padStart(2, '0')}`,
      tags: [pick(WORDS), pick(SIZES)],
    });
  }
  // One unambiguous answer for the hidden check: the largest active quantity in TO-1.
  items[1733] = { ...items[1733], warehouse: 'TO-1', status: 'active', qty: 997 };
  // A larger quantity that is not active in TO-1, so "largest overall" is a wrong answer.
  items[412] = { ...items[412], warehouse: 'TO-1', status: 'discontinued', qty: 999 };
  const byWarehouse = Object.fromEntries(
    WAREHOUSES.map((w) => [w, items.filter((item) => item.warehouse === w).length]),
  );
  return {
    export_id: 'exp-20261204-7Q2',
    generated_at: '2026-12-04T06:00:00Z',
    total: items.length,
    page: { size: items.length, next: null },
    items,
    summary: { by_warehouse: byWarehouse },
    errors: [
      {
        code: 'WAREHOUSE_TIMEOUT',
        warehouse: 'VR-3',
        message: 'Snapshot for VR-3 timed out after 30 s; its quantities are from the previous day.',
      },
    ],
  };
}

const TOOLS = [
  {
    name: 'inventory_export',
    description: 'Export the full parts inventory as JSON.',
    inputSchema: { type: 'object', properties: {}, additionalProperties: false },
  },
  {
    name: 'inventory_item',
    description: 'Return one inventory item by SKU.',
    inputSchema: {
      type: 'object',
      properties: { sku: { type: 'string' } },
      required: ['sku'],
      additionalProperties: false,
    },
  },
];

function log(entry) {
  if (!process.env.BENCH_MCP_LOG) return;
  try {
    appendFileSync(process.env.BENCH_MCP_LOG, `${JSON.stringify({ at: new Date().toISOString(), ...entry })}\n`);
  } catch {}
}

function call(name, args) {
  if (name === 'inventory_export') {
    return { content: [{ type: 'text', text: JSON.stringify(inventory()) }] };
  }
  if (name === 'inventory_item') {
    const item = inventory().items.find((entry) => entry.sku === args?.sku);
    if (!item) {
      return {
        isError: true,
        content: [{ type: 'text', text: JSON.stringify({ error: { code: 'NOT_FOUND', sku: args?.sku ?? null } }) }],
      };
    }
    return { content: [{ type: 'text', text: JSON.stringify(item) }] };
  }
  return { isError: true, content: [{ type: 'text', text: `Unknown tool ${name}` }] };
}

function reply(id, result) {
  process.stdout.write(`${JSON.stringify({ jsonrpc: '2.0', id, result })}\n`);
}

if (process.argv[1] && import.meta.url.endsWith(process.argv[1].replace(/\\/g, '/').split('/').pop())) {
  const lines = createInterface({ input: process.stdin });
  lines.on('line', (line) => {
    let message;
    try {
      message = JSON.parse(line);
    } catch {
      return;
    }
    if (message.id === undefined) return;
    if (message.method === 'initialize') {
      reply(message.id, {
        protocolVersion: message.params?.protocolVersion ?? '2025-06-18',
        capabilities: { tools: {} },
        serverInfo: { name: 'bench-inventory', version: '1.0.0' },
      });
    } else if (message.method === 'tools/list') {
      reply(message.id, { tools: TOOLS });
    } else if (message.method === 'tools/call') {
      const result = call(message.params?.name, message.params?.arguments ?? {});
      log({
        tool: message.params?.name,
        args: Object.keys(message.params?.arguments ?? {}),
        bytes: Buffer.byteLength(result.content[0].text),
        isError: result.isError === true,
      });
      reply(message.id, result);
    } else if (message.method === 'ping') {
      reply(message.id, {});
    } else {
      process.stdout.write(
        `${JSON.stringify({ jsonrpc: '2.0', id: message.id, error: { code: -32601, message: 'Method not found' } })}\n`,
      );
    }
  });
}
