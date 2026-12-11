import { createServer } from 'node:http';
import { once } from 'node:events';

const navigation = Array.from({ length: 60 }, (_, index) =>
  `<a href="/archive/${index}">Archived regional dispatch ${index}: service desk, warehouse contacts, and inventory summaries</a>`).join('\n');
const chrome = `<header><p>North Harbor support centre</p><nav aria-label="Archive">${navigation}</nav></header>`;
const tail = `<footer><nav aria-label="Regional links">${navigation}</nav></footer>`;
const guide = '<main><h1>Dispatch guide</h1><p>Use channel NIGHT-RELAY for after-hours dispatch.</p></main>';
const dashboard = `<main><h1>Dispatch lookup</h1>
  <p>Status before lookup: QUEUE-READY.</p>
  <label for="reference">Dispatch reference</label><input id="reference">
  <button id="lookup" type="button">Look up dispatch</button>
  <p id="result" aria-live="polite"></p>
  <script>
    document.getElementById('lookup').addEventListener('click', () => {
      const result = document.getElementById('result');
      const correct = document.getElementById('reference').value === 'SEA-204';
      result.textContent = 'Looking up dispatch…';
      setTimeout(() => { result.textContent = correct ? 'Receipt: CORAL-749' : 'Reference not found'; }, 100);
    });
  </script>
</main>`;

export async function serveWorkflow() {
  const server = createServer((request, response) => {
    const body = request.url === '/guide' ? guide : request.url === '/dashboard' ? dashboard : null;
    if (!body) {
      response.writeHead(404).end('Missing fixture page');
      return;
    }
    response.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
    response.end(`<!doctype html><title>North Harbor Dispatch</title>${chrome}${body}${tail}`);
  });
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  return {
    url: `http://127.0.0.1:${server.address().port}`,
    close() {
      server.closeAllConnections();
      server.close();
    },
  };
}
