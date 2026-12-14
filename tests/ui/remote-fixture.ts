import { execFileSync } from 'node:child_process';
import { readFileSync, existsSync } from 'node:fs';
import { randomBytes } from 'node:crypto';
import { createServer } from 'node:net';
import { request } from 'node:https';
import path from 'node:path';
import { startDaemon } from './daemon-fixture';
import { startPolarFixture } from '../support/polar-fixture.mjs';

export async function remoteFixture(baseURL: string) {
  const polar = await startPolarFixture();
  const daemon = await startDaemon(new URL(baseURL).origin, { env: { LUMEN_TEST_PRO: '1', LUMEN_TEST_LICENSE_BASE: polar.base } }).catch(async (e) => { await polar.close(); throw e; });
  const close = async () => { try { await daemon.close(); } finally { await polar.close(); } };
  try {
    const { client, data } = daemon;
    const ip = '127.0.0.1';
    const port = await new Promise<number>((resolve, reject) => {
      const probe = createServer().on('error', reject).listen(0, ip, () => {
        const address = probe.address();
        if (!address || typeof address === 'string') { probe.close(); reject(Error('No test port')); return; }
        probe.close(() => resolve(address.port));
      });
    });
    const origin = 'https://' + ip + ':' + port;
    const cert = path.join(data, 'test.crt');
    const key = path.join(data, 'test.key');
    const openssl = 'C:/Program Files/Git/usr/bin/openssl.exe';
    execFileSync(existsSync(openssl) ? openssl : 'openssl', ['req','-x509','-newkey','rsa:2048','-nodes','-days','1','-subj','/CN=localhost','-addext','subjectAltName=IP:127.0.0.1','-keyout',key,'-out',cert], { stdio: 'pipe', windowsHide: true });
    const config = { ip, host: ip, port, cert, key };
    const activate = async () => {
      polar.answers.activate = [200, { id: 'act-fixture', license_key_id: 'lk-1', label: 'fixture' }];
      polar.answers.validate = [200, polar.granted];
      await client.call('license_activate', { key: 'LUMEN-1C285B2D-6CE6-4BC7-B8BE-ADB6A7E304DA' });
    };
    const account = await client.call('add_account', { name: 'Offline', provider: 'claude' });
    const [project] = await client.call('list_workspaces');
    const scope = { project: project.id, account: account.id };
    function post(route: string, value: unknown, token = '', from = origin, nonce = randomBytes(16).toString('hex')) {
      return new Promise<{ status: number; body: Record<string, string> }>((resolve, reject) => {
        const req = request(origin + route, { method: 'POST', ca: readFileSync(cert), agent: false, headers: {
          'Content-Type': 'application/json', Origin: from, Authorization: 'Bearer ' + token, 'X-Lumen-Id': nonce,
        } }, (res) => {
          let data = '';
          res.setEncoding('utf8').on('data', (v) => { data += v; }).on('error', reject).on('end', () => {
            try { resolve({ status: res.statusCode!, body: JSON.parse(data) }); } catch (e) { reject(e); }
          });
        });
        req.setTimeout(15000, () => req.destroy(Error('TLS fixture timeout')));
        req.on('error', reject).end(JSON.stringify(value));
      });
    }
    return { daemon, client, config, activate, scope, post, close, origin };
  } catch (e) { await close(); throw e; }
}
