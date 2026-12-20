import app from './app.mjs';
const { PORT, WORKERS } = process.env;
if (Bun.isMainThread) {
  for (let i = 0; i < +WORKERS; ++i) new Worker(import.meta.url);
} else {
  Bun.serve({ hostname: '127.0.0.1', port: +PORT, reusePort: true, fetch: app.fetch });
  console.log('ready');
}
