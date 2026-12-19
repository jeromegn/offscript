// Start one process per worker on the same loopback port.
import { createServer } from 'node:http';
import app from './app.mjs';

const hostname = '127.0.0.1';
const port = Number(process.argv[2]);
if (!Number.isInteger(port) || port <= 0 || port > 65535) throw new Error('expected a port');

if (globalThis.Bun) {
  Bun.serve({ hostname, port, reusePort: true, fetch: app.fetch });
} else {
  createServer(async (req, res) => {
    try {
      const init = { method: req.method, headers: req.headers };
      if (req.method !== 'GET' && req.method !== 'HEAD') {
        const chunks = [];
        for await (const chunk of req) chunks.push(chunk);
        init.body = Buffer.concat(chunks);
      }
      const response = await app.fetch(new Request('http://' + hostname + req.url, init));
      res.statusCode = response.status;
      response.headers.forEach((value, name) => res.setHeader(name, value));
      res.end(Buffer.from(await response.arrayBuffer()));
    } catch (err) {
      res.statusCode = 500;
      res.end(String(err));
    }
  }).listen({ host: hostname, port, reusePort: true });
}
