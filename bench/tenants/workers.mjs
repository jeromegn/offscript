// One isolated worker per tenant. Retain each initialized handler until sampling ends.
const node = !globalThis.Bun && !globalThis.Deno;
const WorkerClass = node ? (await import('node:worker_threads')).Worker : Worker;
const workers = [];
for (let n = 1; n <= 100; n++) {
  const worker = new WorkerClass(new URL('./worker.mjs', import.meta.url), { type: 'module' });
  workers.push(worker);
  const message = await new Promise((resolve, reject) => {
    if (node) {
      worker.once('message', resolve);
      worker.once('error', reject);
    } else {
      worker.onmessage = e => resolve(e.data);
      worker.onerror = reject;
    }
  });
  if (message !== 'ready') throw new Error('Worker did not finish warmup');
  if (n === 1 || n === 100) {
    console.log('ready ' + n);
    if (globalThis.Deno) await Deno.stdin.read(new Uint8Array(1));
    else await new Promise(resolve => process.stdin.once('data', resolve));
  }
}
for (const worker of workers) worker.terminate();
if (!globalThis.Deno) process.stdin.pause();
