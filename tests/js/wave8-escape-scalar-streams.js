'use strict';

// Wave 8 Track D regressions:
// 1. Intra-procedural Escape Analysis & Scalar Replacement (SROA) for plain
//    objects, iterator result bags, and fixed-length dense arrays.
// 2. node:stream hot paths (Readable.push / emitData, PassThrough fusion,
//    Writable sync onwrite fast exit, uint8ArrayToBuffer view accuracy,
//    Readable.fromWeb / Writable.toWeb / Writable.fromWeb / pipeline).
// 3. Cooperative 16-way concurrent ReadableStream.prototype.pipeTo fairness.

function assert(cond, msg) {
  if (!cond) throw new Error('FAIL: ' + msg);
}

function testSroaSemantics() {
  // 1. Hot loop with non-escaping object literals, own-key overwrites,
  //    { value, done } bags, fixed-length arrays, element writes, and destructuring.
  function hotKernel(n) {
    let acc = 0;
    for (let i = 0; i < n; i++) {
      const bag = { a: i + 1, b: i * 2, tag: 'ok' };
      bag.a = bag.a + 4;
      const pair = [bag.a, bag.b];
      if (pair[0] > pair[1]) {
        const tmp = pair[0];
        pair[0] = pair[1];
        pair[1] = tmp;
      }
      const [lo, hi] = [pair[0] + 1, pair[1] + 2];
      const step = { value: lo + hi + pair.length, done: false };
      if (bag && typeof bag === 'object' && bag !== null && bag !== undefined && !step.done) {
        acc += step.value;
      }
    }
    return acc;
  }
  assert(hotKernel(200) === 61700, 'hotKernel(200) === 61700, got ' + hotKernel(200));

  // 2. 8-slot object and 8-element array + empty {} and [] predicates.
  function testEightSlots(x) {
    const o = {
      k0: x, k1: x + 1, k2: x + 2, k3: x + 3,
      k4: x + 4, k5: x + 5, k6: x + 6, k7: x + 7,
    };
    const a = [o.k0, o.k1, o.k2, o.k3, o.k4, o.k5, o.k6, o.k7];
    const emptyObj = {};
    const emptyArr = [];
    const checks = (emptyObj ? 1 : 0) + (emptyArr ? 1 : 0) + emptyArr.length +
      (typeof emptyObj === 'object' ? 1 : 0) + (typeof emptyArr === 'object' ? 1 : 0) +
      (emptyObj == null ? 100 : 0) + (emptyArr === null ? 100 : 0);
    return a[0] + a[3] + a[7] + a.length + checks;
  }
  assert(testEightSlots(10) === 52, 'testEightSlots(10) === 52, got ' + testEightSlots(10));

  // 3. Split representation with undefined, string, boolean, null, and Number fields.
  function testMixedSplitValues(flag) {
    const o = {
      u: undefined,
      s: 'hi',
      n: 12.5,
      b: true,
      z: null,
    };
    const a = [undefined, 'yo', 7.5];
    const uPlus = o.u + 1;
    const aUndefPlus = a[0] + 1;
    assert(Number.isNaN(uPlus) && Number.isNaN(aUndefPlus), 'undefined + 1 must be NaN');
    assert(o.s + '!' === 'hi!' && a[1] + '?' === 'yo?', 'string concat from split');
    assert(o.n + a[2] === 20, 'numeric addition from split');
    assert((o.b ? 10 : 20) + (o.z === null ? 5 : 0) === (flag ? 15 : 15), 'bool/null fields');
  }
  testMixedSplitValues(true);

  // 4. Side-effect evaluation order (including unused fields & dropped literals).
  {
    const log = [];
    const step = (tag, val) => { log.push(tag); return val; };
    function evalOrder() {
      ({ dead1: step('d1', 1), dead2: step('d2', 2) });
      [step('a0', 3), step('a1', 4)];
      const o = { first: step('f1', 10), unused: step('f2', 20), third: step('f3', 30) };
      const arr = [step('e0', 100), step('e1', 200), step('e2', 300)];
      return o.first + o.third + arr[0] + arr[2];
    }
    assert(evalOrder() === 440, 'evalOrder sum');
    assert(
      log.join(',') === 'd1,d2,a0,a1,f1,f2,f3,e0,e1,e2',
      'exact evaluation order: ' + log.join(','),
    );
  }

  // 5. Sibling branches & sequential blocks reusing slots + loop-carried object escape.
  function siblingAndLoopCarried(n, branch) {
    let branchVal;
    if (branch) {
      const x = { p: n + 1, q: n + 2 };
      branchVal = x.p * x.q;
    } else {
      const y = [n + 3, n + 4];
      branchVal = y[0] * y[1];
    }
    let prev = { v: 1 };
    let carried = 0;
    for (let i = 0; i < 5; i++) {
      carried += prev.v;
      prev = { v: i + 10 };
    }
    return branchVal + carried + prev.v;
  }
  assert(siblingAndLoopCarried(4, true) === 30 + 47 + 14, 'sibling true');
  assert(siblingAndLoopCarried(4, false) === 56 + 47 + 14, 'sibling false');

  // 6. Object.prototype & Array.prototype monkey-patching soundness.
  {
    let protoSetCount = 0;
    Object.defineProperty(Object.prototype, '__w8InheritedGet', {
      configurable: true,
      get() { return 77; },
    });
    Object.defineProperty(Object.prototype, '__w8InheritedSet', {
      configurable: true,
      set(v) { protoSetCount += v; },
    });
    Object.defineProperty(Object.prototype, '__w8OwnShadow', {
      configurable: true,
      set(_v) { protoSetCount += 10000; },
    });
    Object.defineProperty(Array.prototype, 1, {
      configurable: true,
      get() { return 333; },
    });

    try {
      const readInherited = (v) => {
        const o = { __w8OwnShadow: v };
        o.__w8OwnShadow = v + 5; // Own data property overwrite: MUST NOT trigger prototype setter!
        o.__w8InheritedSet = 9; // Missing own property: MUST trigger prototype setter!
        return o.__w8OwnShadow + o.__w8InheritedGet;
      };
      assert(readInherited(10) === 92, 'Object.prototype getter observed');
      assert(protoSetCount === 9, 'Object.prototype setter observed only for non-own key: ' + protoSetCount);

      const oobArrayRead = (v) => {
        const a = [v];
        return a[0] + a[1];
      };
      const holeyArrayRead = (v) => {
        // eslint-disable-next-line no-sparse-arrays
        const a = [v, , 4];
        return a[0] + a[1] + a[2];
      };
      assert(oobArrayRead(7) === 340, 'out-of-bounds array read hits Array.prototype[1]');
      assert(holeyArrayRead(6) === 343, 'holey array read hits Array.prototype[1]');

      // Patched Array.prototype[Symbol.iterator] cold materialization fallback.
      const origIter = Array.prototype[Symbol.iterator];
      Array.prototype[Symbol.iterator] = function* () {
        yield 901;
        yield 902;
      };
      try {
        const destructPatched = (a, b) => {
          const [u, v] = [a, b];
          return u + v;
        };
        assert(destructPatched(1, 2) === 1803, 'patched Array.prototype[Symbol.iterator] respected');
      } finally {
        Array.prototype[Symbol.iterator] = origIter;
      }
    } finally {
      delete Object.prototype.__w8InheritedGet;
      delete Object.prototype.__w8InheritedSet;
      delete Object.prototype.__w8OwnShadow;
      delete Array.prototype[1];
    }
  }
}

async function testNodeStreams() {
  const stream = process.getBuiltinModule('node:stream');
  const { Readable, Writable, PassThrough, Duplex } = stream;

  // 1. Synchronous Writable callback timing invariant:
  //    - write(chunk) without cb updates state synchronously without scheduling cb.
  //    - write(chunk, cb) ALWAYS invokes cb asynchronously on nextTick!
  {
    const order = [];
    const sink = new Writable({
      write(chunk, _enc, cb) {
        order.push('write:' + chunk.toString());
        cb();
      },
    });
    sink.write('a');
    assert(sink.writableLength === 0, 'sync write without cb updated writableLength inline');
    let cbSync = true;
    sink.write('b', () => {
      order.push(cbSync ? 'cb:sync-BUG' : 'cb:async');
    });
    cbSync = false;
    order.push('after-write-b');
    await new Promise((resolve) => process.nextTick(resolve));
    assert(
      order.join(',') === 'write:a,write:b,after-write-b,cb:async',
      'Writable cb timing preserved: ' + order.join(','),
    );
  }

  // 2. uint8ArrayToBuffer view accuracy on sliced Uint8Array, Int16Array, DataView.
  {
    const backing = new Uint8Array([10, 65, 66, 67, 99]);
    const sub = new Uint8Array(backing.buffer, 1, 3); // 'ABC'
    const i16 = new Int16Array(backing.buffer, 0, 2);
    const dv = new DataView(backing.buffer, 2, 2); // 'BC'

    const seen = [];
    const pt = new PassThrough();
    pt.on('data', (b) => {
      assert(Buffer.isBuffer(b), 'chunk converted to Buffer');
      seen.push(b);
    });
    pt.write(sub);
    pt.write(i16);
    pt.write(dv);
    assert(seen[0].toString('utf8') === 'ABC', 'sliced Uint8Array view preserved');
    assert(seen[0].buffer === backing.buffer, 'zero-copy shared ArrayBuffer preserved');
    assert(seen[1].byteLength === 4 && seen[1][0] === 10 && seen[1][1] === 65, 'Int16Array view');
    assert(seen[2].toString('utf8') === 'BC', 'DataView view');
  }

  // 3. Fused PassThrough re-entrancy: pause(), nested write(), cork/uncork, multi-listener.
  {
    const pt = new PassThrough();
    const out = [];
    pt.on('data', (chunk) => {
      const s = chunk.toString();
      out.push('L1:' + s);
      if (s === 'first') {
        // Re-entrant write while W_WRITING is active must buffer in order!
        pt.write('second');
        pt.pause();
      }
    });
    pt.on('data', (chunk) => {
      out.push('L2:' + chunk.toString());
    });
    pt.write('first');
    assert(pt.isPaused(), 'PassThrough paused inside data listener');
    assert(out.join(',') === 'L1:first,L2:first', 'second write buffered while paused: ' + out.join(','));
    pt.resume();
    await new Promise((resolve) => process.nextTick(resolve));
    assert(
      out.join(',') === 'L1:first,L2:first,L1:second,L2:second',
      'buffered re-entrant write drained on resume: ' + out.join(','),
    );
  }

  // 4. Next.js Fizz SSR streaming path: Readable.fromWeb -> PassThrough -> Writable (32 chunks)
  //    plus backpressure & drain, Writable.toWeb, Writable.fromWeb, Duplex.fromWeb, and pipeline.
  {
    const encoder = new TextEncoder();
    const webReadable = new ReadableStream({
      start(controller) {
        for (let i = 0; i < 32; i++) {
          controller.enqueue(encoder.encode('<div>chunk-' + i + '</div>'));
        }
        controller.close();
      },
    });
    const nodeReadable = Readable.fromWeb(webReadable);
    const passThrough = new PassThrough();
    const collected = [];
    let drains = 0;
    const dest = new Writable({
      highWaterMark: 64,
      write(chunk, _enc, cb) {
        collected.push(chunk.toString('utf8'));
        if (collected.length % 8 === 0) {
          setTimeout(cb, 1);
        } else {
          cb();
        }
      },
    });
    dest.on('drain', () => { drains++; });
    const finished = new Promise((resolve, reject) => {
      dest.on('finish', resolve);
      dest.on('error', reject);
    });
    nodeReadable.pipe(passThrough).pipe(dest);
    await finished;
    assert(collected.length === 32, '32 Fizz chunks delivered, got ' + collected.length);
    assert(collected[0] === '<div>chunk-0</div>' && collected[31] === '<div>chunk-31</div>', 'chunk contents');
    assert(drains >= 1, 'backpressure drain fired');

    // Writable.toWeb & Writable.fromWeb round-trip
    const webSinkChunks = [];
    const webWritable = new WritableStream({
      write(c) { webSinkChunks.push(Buffer.from(c).toString('utf8')); },
    });
    const fromWebWritable = Writable.fromWeb(webWritable);
    fromWebWritable.write('alpha-');
    fromWebWritable.write(encoder.encode('beta'));
    await new Promise((resolve) => fromWebWritable.end(resolve));
    assert(webSinkChunks.join('') === 'alpha-beta', 'Writable.fromWeb output: ' + webSinkChunks.join(''));

    const nodeSinkChunks = [];
    const slowNodeSink = new Writable({
      highWaterMark: 4,
      write(chunk, _enc, cb) {
        nodeSinkChunks.push(chunk.toString('utf8'));
        process.nextTick(cb);
      },
    });
    const toWebWritable = Writable.toWeb(slowNodeSink);
    const srcForToWeb = new ReadableStream({
      start(c) {
        for (let i = 0; i < 6; i++) c.enqueue(encoder.encode('p' + i));
        c.close();
      },
    });
    await srcForToWeb.pipeTo(toWebWritable);
    assert(nodeSinkChunks.join(',') === 'p0,p1,p2,p3,p4,p5', 'Writable.toWeb output');

    // stream.promises.pipeline(ReadableStream, PassThrough, Writable)
    const pipeChunks = [];
    const pipeWebSrc = new ReadableStream({
      start(c) {
        for (let i = 0; i < 12; i++) c.enqueue(encoder.encode('w' + i));
        c.close();
      },
    });
    const pipeDest = new Writable({
      write(chunk, _enc, cb) {
        pipeChunks.push(chunk.toString('utf8'));
        cb();
      },
    });
    await stream.promises.pipeline(pipeWebSrc, new PassThrough(), pipeDest);
    assert(pipeChunks.length === 12 && pipeChunks[11] === 'w11', 'pipeline Web->PassThrough->Writable');

    // Duplex.fromWeb
    const ts = new TransformStream({
      transform(chunk, ctrl) { ctrl.enqueue(encoder.encode(Buffer.from(chunk).toString().toUpperCase())); },
    });
    const dup = Duplex.fromWeb({ readable: ts.readable, writable: ts.writable });
    const dupOut = [];
    dup.on('data', (c) => dupOut.push(c.toString('utf8')));
    const dupEnd = new Promise((resolve) => dup.on('end', resolve));
    dup.write('hello ');
    dup.end('stream');
    await dupEnd;
    assert(dupOut.join('') === 'HELLO STREAM', 'Duplex.fromWeb: ' + dupOut.join(''));
  }
}

async function testConcurrentWebStreamsPipeTo() {
  // 16 concurrent 32-chunk streams piped simultaneously.
  // With cooperative activePipeCount batching (cap = 8 when activePipeCount > 1),
  // stream 15 MUST deliver its first batch of 8 chunks BEFORE stream 0 delivers chunk 31!
  const NUM_STREAMS = 16;
  const CHUNKS_PER_STREAM = 32;
  const globalTimeline = [];
  const perStream = Array.from({ length: NUM_STREAMS }, () => []);

  const pipes = [];
  for (let s = 0; s < NUM_STREAMS; s++) {
    const rs = new ReadableStream({
      start(c) {
        for (let k = 0; k < CHUNKS_PER_STREAM; k++) {
          c.enqueue(k);
        }
        c.close();
      },
    });
    const ws = new WritableStream({
      write(chunk) {
        perStream[s].push(chunk);
        globalTimeline.push(s * 100 + chunk);
      },
    });
    pipes.push(rs.pipeTo(ws));
  }
  await Promise.all(pipes);

  assert(
    globalTimeline.length === NUM_STREAMS * CHUNKS_PER_STREAM,
    'all 512 chunks delivered: ' + globalTimeline.length,
  );
  for (let s = 0; s < NUM_STREAMS; s++) {
    assert(perStream[s].length === CHUNKS_PER_STREAM, 'stream ' + s + ' length');
    for (let k = 0; k < CHUNKS_PER_STREAM; k++) {
      assert(perStream[s][k] === k, 'stream ' + s + ' order at ' + k);
    }
  }

  const firstStreamLastChunkPos = globalTimeline.indexOf(0 * 100 + (CHUNKS_PER_STREAM - 1));
  const lastStreamFirstChunkPos = globalTimeline.indexOf((NUM_STREAMS - 1) * 100 + 0);
  assert(
    lastStreamFirstChunkPos > 0 && lastStreamFirstChunkPos < firstStreamLastChunkPos,
    '16 concurrent pipes interleaved fairly (lastStream first=' +
      lastStreamFirstChunkPos + ', firstStream last=' + firstStreamLastChunkPos + ')',
  );
  // First 8 entries belong to stream 0's first batch, entry 8 belongs to stream 1!
  assert(
    globalTimeline[0] === 0 && globalTimeline[7] === 7 && globalTimeline[8] === 100,
    '8-chunk cooperative batch boundary under multi-stream contention',
  );

  // Abort & error cleanup: ensure activePipeCount resets cleanly so a subsequent
  // single-stream 32-chunk pipe drains all 32 chunks in a single turn before a
  // sibling microtask queued after the first write!
  {
    const ac = new AbortController();
    const rsAbort = new ReadableStream({
      start(c) {
        for (let i = 0; i < 20; i++) c.enqueue(i);
      },
    });
    let seenBeforeAbort = 0;
    const wsAbort = new WritableStream({
      write() {
        seenBeforeAbort++;
        if (seenBeforeAbort === 3) ac.abort(new Error('stop-now'));
      },
    });
    let abortErr = null;
    try {
      await rsAbort.pipeTo(wsAbort, { signal: ac.signal });
    } catch (e) {
      abortErr = e;
    }
    assert(abortErr && abortErr.message === 'stop-now', 'abort propagated');

    // Now only 1 pipe is active: budget must be 32 (all 32 chunks drain before
    // a microtask scheduled during chunk 0's write!).
    const singleLog = [];
    const rsSingle = new ReadableStream({
      start(c) {
        for (let i = 0; i < 32; i++) c.enqueue(i);
        c.close();
      },
    });
    const wsSingle = new WritableStream({
      write(chunk) {
        singleLog.push('c' + chunk);
        if (chunk === 0) queueMicrotask(() => singleLog.push('microtask'));
      },
    });
    await rsSingle.pipeTo(wsSingle);
    assert(
      singleLog.indexOf('microtask') === 32,
      'single active pipe drained all 32 chunks in one batch after abort cleanup: pos=' +
        singleLog.indexOf('microtask'),
    );
  }
}

async function main() {
  testSroaSemantics();
  if (typeof ReadableStream === 'function') {
    await testConcurrentWebStreamsPipeTo();
  }
  if (typeof process === 'object' && typeof process.getBuiltinModule === 'function') {
    await testNodeStreams();
  }
  console.log('wave8-escape-scalar-streams ok');
}

main().catch((err) => {
  console.error(err);
  if (typeof process === 'object') process.exitCode = 1;
  throw err;
});
