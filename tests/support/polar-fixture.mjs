// UI tests only: a loopback stand-in for Polar's public licence endpoints, so the daemon's
// Lumen Pro licence is tested without the real store. Each endpoint answers what the test set.
import http from 'node:http';

const granted = { status: 'granted', benefit_id: '00000000-0000-4000-8000-00000000b001', expires_at: null };

export async function startPolarFixture() {
  const answers = {
    activate: [200, { id: 'act-fixture', license_key_id: 'lk-1', label: 'fixture' }],
    validate: [200, granted],
    // Validation of the key alone, without this PC's activation.
    alone: [404, { error: 'ResourceNotFound', detail: 'License key is revoked' }],
    deactivate: [204, null],
  };
  const seen = [];
  const server = http.createServer(async (req, res) => {
    let body = '';
    for await (const chunk of req) body += chunk;
    const name = req.url?.match(/^\/v1\/customer-portal\/license-keys\/(activate|validate|deactivate)$/)?.[1];
    if (req.method !== 'POST' || !name) return res.writeHead(404).end();
    let parsed;
    try {
      parsed = JSON.parse(body || '{}');
    } catch {
      seen.push({ name, body: 'not JSON' });
      return res.writeHead(400).end();
    }
    seen.push({ name, body: parsed });
    const [code, reply] = answers[name === 'validate' && !parsed.activation_id ? 'alone' : name];
    if (reply === null) return res.writeHead(code).end();
    res.writeHead(code, { 'content-type': 'application/json' }).end(JSON.stringify(reply));
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  return {
    base: `http://127.0.0.1:${server.address().port}/`,
    answers,
    seen,
    granted,
    close: () => new Promise((resolve) => server.close(resolve)),
  };
}
