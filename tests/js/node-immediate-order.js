// Node.js runs each setImmediate callback as its own turn: nextTicks, then
// promise jobs, until both queues are empty, before the next immediate.
// Timers and immediates queued meanwhile wait for the whole batch.
// The plain script runner only checks compilation. The CLI test runs this.
// Node.js runs it unmodified and prints the same lines.
const builtin = typeof process === 'object' && process.getBuiltinModule;
if (builtin) {
  const { AsyncLocalStorage } = process.getBuiltinModule('node:async_hooks');
  const store = new AsyncLocalStorage();
  const job = (fn) => { Promise.resolve().then(fn); };
  let log = [];
  const note = (name) => { log.push(name); };
  const settle = () => new Promise((resolve) => setTimeout(resolve, 20));

  const cases = {
    // The reported case, and jobs with no nextTick pending.
    tick_then_job() {
      setImmediate(() => { note('i1'); job(() => note('m1')); process.nextTick(note, 't1'); });
      setImmediate(() => { note('i2'); queueMicrotask(() => note('m2')); });
      setImmediate(note, 'i3');
      return 'i1 t1 m1 i2 m2 i3';
    },
    // Ticks and jobs that queue each other finish before the next immediate.
    recursive() {
      setImmediate(() => {
        note('i1');
        process.nextTick(() => {
          note('t1');
          job(() => note('t1.m'));
          process.nextTick(note, 't1.t');
        });
        job(() => {
          note('m1');
          process.nextTick(() => { note('m1.t'); job(() => note('m1.t.m')); });
          job(() => note('m1.m'));
        });
      });
      setImmediate(note, 'i2');
      return 'i1 t1 t1.t m1 t1.m m1.m m1.t m1.t.m i2';
    },
    async_callback() {
      setImmediate(async () => { for (let i = 0; i < 3; i++) { note('a' + i); await null; } note('done'); });
      setImmediate(note, 'i2');
      return 'a0 a1 a2 done i2';
    },
    // A due timer must not run inside a batch, nor new immediates join it.
    batch_boundary() {
      setImmediate(() => {
        note('i1');
        setTimeout(note, 1, 'timer');
        const end = Date.now() + 4;
        while (Date.now() < end);
        setImmediate(note, 'next1');
        job(() => setImmediate(note, 'next2'));
      });
      setImmediate(() => { note('i2'); job(() => note('m2')); });
      setImmediate(note, 'i3');
      // Whether the timer precedes the new batch is a separate rule.
      return [() => log.filter((name) => name !== 'timer').join(' ') + (log.indexOf('timer') > 3), 'i1 i2 m2 i3 next1 next2true'];
    },
    // A job may cancel the following immediates, including the last one.
    clear_from_job() {
      setImmediate(() => { note('i1'); job(() => { clearImmediate(second); clearImmediate(last); }); });
      const second = setImmediate(note, 'cleared');
      setImmediate((...args) => { note('i3:' + args); }, 1, undefined, 'x', 4);
      const last = setImmediate(note, 'cleared');
      return 'i1 i3:1,,x,4';
    },
    async_context() {
      const see = (name) => note(name + ':' + store.getStore());
      store.run('a', () => setImmediate(() => { see('i1'); job(() => see('m1')); process.nextTick(see, 't1'); }));
      store.run('b', () => setImmediate(() => { see('i2'); job(() => see('m2')); }));
      setImmediate(see, 'i3');
      return 'i1:a t1:a m1:a i2:b m2:b i3:undefined';
    },
    // Offscript reports through the global error event, Node.js through process.
    // With a handler installed, a throw neither repeats nor drops anything.
    // Node.js orders the thrower's leftover ticks differently; compare sets.
    throwing_callback() {
      const caught = (error) => note('caught ' + error.message);
      if (typeof addEventListener === 'function') {
        addEventListener('error', (event) => { event.preventDefault(); caught(event.error); }, { once: true });
      } else process.once('uncaughtException', caught);
      setImmediate(() => { note('i1'); process.nextTick(note, 't1'); job(() => note('m1')); throw new Error('boom'); });
      setImmediate(() => { note('i2'); job(() => note('m2')); });
      setImmediate(note, 'i3');
      return [() => [...log].sort().join(' ') + (log.indexOf('m2') < log.indexOf('i3')), 'caught boom i1 i2 i3 m1 m2 t1true'];
    },
  };

  (async () => {
    let failed = 0;
    for (const name in cases) {
      log = [];
      let expected = cases[name]();
      await settle();
      let actual;
      if (typeof expected === 'string') actual = log.join(' ');
      else { actual = expected[0](); expected = expected[1]; }
      if (actual === expected) console.log('ok ' + name);
      else { failed++; console.log('FAIL ' + name + '\n  expected ' + expected + '\n  actual   ' + actual + '\n  log      ' + log.join(' ')); }
    }
    if (failed) process.exit(1);
  })();
}
