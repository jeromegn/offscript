import cluster from 'node:cluster';
import http from 'node:http';
import app from './app.mjs';
const { PORT, WORKERS } = process.env;
if (cluster.isPrimary) {
  for (let i = 0; i < +WORKERS; ++i) cluster.fork();
} else {
  async function handle(req, res) {
    let body;
    if (req.method !== 'GET' && req.method !== 'HEAD') {
      const chunks = [];
      for await (const chunk of req) chunks.push(chunk);
      body = Buffer.concat(chunks);
    }
    const response = await app.fetch(new Request('http://127.0.0.1' + req.url,
      { method: req.method, headers: req.headers, body }));
    res.statusCode = response.status;
    response.headers.forEach((value, name) => res.setHeader(name, value));
    res.end(Buffer.from(await response.arrayBuffer()));
  }
  http.createServer((req, res) => handle(req, res).catch(err => {
    res.statusCode = 500;
    res.end(String(err));
  })).listen(+PORT, '127.0.0.1', () => console.log('ready', process.pid));
}
