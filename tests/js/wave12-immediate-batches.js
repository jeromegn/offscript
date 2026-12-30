// setImmediate batches that start other batches: each runs after ticks, jobs
// and rejection reports, long chains are not slowed down like nested timers,
// and timers still get their turn between batches.
// The plain script runner only checks compilation. With `run --node`, and in
// Node.js, it prints the lines in wave12-immediate-batches.node.stdout.
const builtin = typeof process === 'object' && process.getBuiltinModule;
if (builtin) {
  const { AsyncLocalStorage } = process.getBuiltinModule('node:async_hooks');
  const store = new AsyncLocalStorage();
  const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  const turn = () => new Promise((resolve) => setImmediate(resolve));
  (async () => {
    // Longer than the limit of batches in one host turn, several times over.
    const start = Date.now();
    let depth = 0;
    await new Promise((resolve) => {
      const step = () => { if (++depth === 500) resolve(); else setImmediate(step); };
      setImmediate(step);
    });
    const elapsed = Date.now() - start;
    console.log('chain', depth, elapsed < 1000 ? 'fast' : 'slow: ' + elapsed);

    // Ticks and jobs of one batch end before the next batch.
    const log = [];
    for (let i = 0; i < 3; i++) {
      setImmediate(() => {
        log.push('i' + i);
        process.nextTick(() => log.push('t' + i));
        Promise.resolve().then(() => log.push('m' + i));
        setImmediate(() => log.push('n' + i));
      });
    }
    log.push('sync');
    process.nextTick(() => log.push('tick'));
    await turn();
    await turn();
    console.log(log.join(' '));

    // A chain that never ends by itself lets a timer end it.
    let running = true, batches = 0;
    const spin = () => { batches++; if (running) setImmediate(spin); };
    setTimeout(() => { running = false; }, 20);
    spin();
    await wait(60);
    const seen = batches;
    await wait(20);
    console.log('timer ended the chain', !running, seen > 1, seen === batches);

    // Contexts, arguments, and cancellation of the only entry of a batch.
    const got = [];
    store.run('a', () => setImmediate((...args) => got.push(store.getStore(), ...args), 1, 2));
    setImmediate(() => got.push(String(store.getStore())));
    await turn();
    clearImmediate(setImmediate(() => got.push('cleared')));
    await turn();
    console.log(got.join(' '));

    // A callback that throws: the rest of its batch and the next batch run.
    const order = [];
    const caught = (error) => order.push('caught ' + error.message);
    if (typeof addEventListener === 'function') {
      addEventListener('error', (event) => { event.preventDefault(); caught(event.error); }, { once: true });
    } else process.once('uncaughtException', caught);
    setImmediate(() => { setImmediate(() => order.push('next')); throw new Error('boom'); });
    setImmediate(() => order.push('rest'));
    await wait(20);
    console.log(order.join(', '));
  })();
}
