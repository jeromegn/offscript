// The nextTick queue: order and arguments through growth, reuse after a burst,
// and ticks queued by ticks.
// The plain script runner only checks compilation. With `run --node`, and in
// Node.js, it prints the line in wave11-next-tick.node.stdout.
const builtin = typeof process === 'object' && process.getBuiltinModule;
if (builtin) {
  const eq = (actual, expected, label) => {
    if (actual !== expected) throw new Error(label + ': expected ' + expected + ', got ' + actual);
  };
  const settle = () => new Promise((resolve) => setImmediate(resolve));
  (async () => {
    eq(process.nextTick.length, 1, 'length');
    // Every number of arguments, with explicit undefined ones.
    for (let n = 0; n < 7; n++) {
      const args = [];
      for (let i = 0; i < n; i++) args.push(i % 3 === 1 ? undefined : i);
      let got = null;
      process.nextTick(function () { got = Array.prototype.slice.call(arguments); }, ...args);
      eq(got, null, 'asynchronous');
      await settle();
      eq(got.length, n, 'count of arguments');
      for (let i = 0; i < n; i++) eq(got[i], args[i], 'argument');
    }
    // Bursts around the capacities, twice so that a grown queue is reused.
    for (const size of [1, 63, 64, 65, 127, 129, 256, 257, 300, 1000, 5000, 3]) {
      for (let again = 0; again < 2; again++) {
        let expected = 0;
        for (let i = 0; i < size; i++) {
          const at = i;
          const run = (a, b) => {
            eq(expected++, at, 'order of ' + size);
            if (at % 4 === 1) eq(a, at, 'first argument');
            if (at % 4 === 2) eq(b, 'b' + at, 'second argument');
          };
          if (i % 4 === 1) process.nextTick(run, i);
          else if (i % 4 === 2) process.nextTick(run, i, 'b' + i);
          else process.nextTick(run);
        }
        await settle();
        eq(expected, size, 'all of ' + size);
      }
    }
    // Ticks that queue ticks wrap around the ring without draining it.
    let depth = 0;
    const again = (left, tag) => {
      eq(tag, 'tag', 'nested argument');
      depth++;
      if (left > 0) process.nextTick(again, left - 1, tag);
      if (left % 50 === 0) for (let i = 0; i < 90; i++) process.nextTick(() => { depth++; }, i);
    };
    process.nextTick(again, 400, 'tag');
    await settle();
    eq(depth, 401 + 9 * 90, 'nested');
    try {
      process.nextTick(1);
      eq(0, 1, 'invalid callback accepted');
    } catch (error) {
      eq(error.code, 'ERR_INVALID_ARG_TYPE', 'invalid callback');
    }
    console.log('next tick ok');
  })().catch((error) => console.log(String(error)));
}
