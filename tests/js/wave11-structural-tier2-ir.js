'use strict';

function eq(actual, expected, label) {
  if (actual !== expected) {
    throw new Error(
      label + ': expected ' + JSON.stringify(expected) + ', got ' + JSON.stringify(actual)
    );
  }
}

// 1. ES2022 Class FieldDefineRun: string-literal keys, fresh `{}` / `[]`, numeric/boolean/null/undefined
{
  class H3LikeEvent {
    '__is_event__' = true;
    node;
    web;
    context = {};
    items = [];
    _method;
    _path = '/api/greet';
    _handled = false;
    _status = -1;
    _meta = null;
    constructor(req, res) {
      this.node = { req, res };
    }
  }

  let prevCtx = null;
  let prevItems = null;
  for (let i = 0; i < 120; i++) {
    const ev = new H3LikeEvent(i, i + 1);
    eq(ev.__is_event__, true, 'str-key field ' + i);
    eq(ev.node.req, i, 'ctor req ' + i);
    eq(ev.web, undefined, 'undef field ' + i);
    eq(ev._path, '/api/greet', 'str val field ' + i);
    eq(ev._handled, false, 'bool field ' + i);
    eq(ev._status, -1, 'neg num field ' + i);
    eq(ev._meta, null, 'null field ' + i);
    eq(Object.getPrototypeOf(ev.context), Object.prototype, 'fresh obj proto');
    eq(Array.isArray(ev.items), true, 'fresh arr');
    eq(ev.items.length, 0, 'fresh arr len');
    ev.context.idx = i;
    ev.items.push(i);
    if (prevCtx !== null) {
      eq(prevCtx === ev.context, false, 'fresh {} must not alias across instances');
      eq(prevCtx.idx, i - 1, 'prior {} unaffected');
      eq(prevItems === ev.items, false, 'fresh [] must not alias across instances');
      eq(prevItems[0], i - 1, 'prior [] unaffected');
    }
    prevCtx = ev.context;
    prevItems = ev.items;
  }

  // Subclass inheriting base field run + adding its own string-key & container run + array-index exclusion
  class SubEvent extends H3LikeEvent {
    'sub-tag' = 'child';
    extra = {};
    '0' = 'zero-indexed';
    '__proto__' = { customProtoProp: 42 };
    constructor(req, res) {
      super(req, res);
    }
  }
  for (let i = 0; i < 40; i++) {
    const sub = new SubEvent(10 + i, 20 + i);
    eq(sub.__is_event__, true, 'sub base field');
    eq(sub['sub-tag'], 'child', 'sub str field');
    eq(sub['0'], 'zero-indexed', 'sub index field');
    eq(Object.prototype.hasOwnProperty.call(sub, '__proto__'), true, 'define __proto__ field');
    eq(sub.__proto__.customProtoProp, 42, 'own __proto__ value');
    sub.extra.k = i;
    eq(sub.context.k, undefined, 'distinct fresh objects');
  }
}

// 2. Deep lexical captured-binding getters (depths 0..5) + CJS-style getter export objects
{
  function makeNestedExports(seed) {
    let d0 = seed + 1;
    return (function (a) {
      let d1 = a + 2;
      return (function (b) {
        let d2 = b + 3;
        return (function (c) {
          let d3 = c + 4;
          const exportsObj = {};
          Object.defineProperty(exportsObj, 'g0', { enumerable: true, get: function () { return d3; } });
          Object.defineProperty(exportsObj, 'g1', { enumerable: true, get: function () { return d2; } });
          Object.defineProperty(exportsObj, 'g2', { enumerable: true, get: function () { return d1; } });
          Object.defineProperty(exportsObj, 'g3', { enumerable: true, get: function () { return d0; } });
          exportsObj.bump = function () {
            d0 += 10;
            d1 += 20;
            d2 += 30;
            d3 += 40;
          };
          return exportsObj;
        })(d2);
      })(d1);
    })(d0);
  }

  const exp = makeNestedExports(100);
  let total = 0;
  for (let i = 0; i < 200; i++) {
    total += exp.g0 + exp.g1 + exp.g2 + exp.g3;
    if (i === 99) exp.bump();
  }
  // Before bump (100 iters): d0=101, d1=103, d2=106, d3=110 => sum=420 * 100 = 42000
  // After bump (100 iters): d0=111, d1=123, d2=136, d3=150 => sum=520 * 100 = 52000
  eq(total, 94000, 'multi-depth captured_binding getter sum');
}

// 3. Inline SIMD / overlapping-word String equality (u8 & u16, subslices, Map lookup) + TypedArray copyWithin
{
  const asciiSeed = '/data/src/github.com/jeromegn/offscript/target/framework-check/next/.next/standalone/.next/server/app-paths-manifest.json';
  const wideSeed = '\u03b1\u03b2\u03b3/server/\u20ac/chunks/routes/renderer.mjs?name=\u{1f680}_Robin_0123456789abcdef';
  const map = new Map();

  for (let len = 0; len <= asciiSeed.length; len++) {
    const a = ('!' + asciiSeed.slice(0, len)).slice(1);
    const b = ('?' + asciiSeed.slice(0, len)).slice(1);
    eq(a === b, true, 'u8 eq len=' + len);
    map.set(a, len);
    eq(map.get(b), len, 'Map u8 hit len=' + len);
    if (len > 0) {
      const mid = len >> 1;
      const diffMid = ('#' + asciiSeed.slice(0, mid) + 'Z' + asciiSeed.slice(mid + 1, len)).slice(1);
      eq(a === diffMid, asciiSeed[mid] === 'Z', 'u8 diff mid len=' + len);
      const diffEnd = ('#' + asciiSeed.slice(0, len - 1) + '~').slice(1);
      eq(a === diffEnd, false, 'u8 diff end len=' + len);
    }
  }

  for (let len = 0; len <= wideSeed.length; len++) {
    const a = ('\u03bb' + wideSeed.slice(0, len)).slice(1);
    const b = ('\u03bc' + wideSeed.slice(0, len)).slice(1);
    eq(a === b, true, 'u16 eq len=' + len);
    if (len > 0) {
      const diffEnd = ('\u03bd' + wideSeed.slice(0, len - 1) + '\u2603').slice(1);
      eq(a === diffEnd, false, 'u16 diff end len=' + len);
    }
  }

  // Overlap-safe dynamic memory.copy / TypedArray.prototype.copyWithin across 0..=160 bytes
  const ref = new Uint8Array(256);
  for (let i = 0; i < 256; i++) ref[i] = (i * 53 + 7) & 0xff;
  const sizes = [0, 1, 2, 3, 4, 7, 8, 9, 15, 16, 17, 31, 32, 33, 63, 64, 65, 127, 128, 129, 160];
  const pairs = [[24, 24], [25, 24], [24, 25], [37, 24], [24, 37], [140, 12]];
  for (let si = 0; si < sizes.length; si++) {
    const sz = sizes[si];
    for (let pi = 0; pi < pairs.length; pi++) {
      const dst = pairs[pi][0];
      const src = pairs[pi][1];
      const buf = new Uint8Array(ref);
      buf.copyWithin(dst, src, src + sz);
      for (let k = 0; k < 256; k++) {
        const exp = (k >= dst && k < dst + sz) ? ref[src + (k - dst)] : ref[k];
        if (buf[k] !== exp) {
          throw new Error('copyWithin mismatch sz=' + sz + ' dst=' + dst + ' src=' + src + ' k=' + k);
        }
      }
    }
  }
}

// 4. Large multi-branch polymorphic/monomorphic dispatch + tag/typeof/equality micro-helpers
{
  function serializeLikeFlight(node, ctx, depth, flags, tag) {
    if (node === null || node === undefined) return 'N';
    const t = typeof node;
    if (t === 'string') return 'S:' + node.length;
    if (t === 'number') return (node & 1) === 1 ? 'O:' + node : 'E:' + node;
    if (t === 'boolean') return node ? 'T' : 'F';
    if (t === 'function') return 'FN';
    if (t === 'object') {
      if (Array.isArray(node)) {
        let acc = '[';
        for (let i = 0; i < node.length; i++) {
          if (i > 0) acc += ',';
          acc += serializeLikeFlight(node[i], ctx, depth + 1, flags | 1, tag);
        }
        return acc + ']';
      }
      if (node.$$typeof === ctx.elementSymbol) {
        const p = node.props;
        return (
          '<' +
          node.type +
          ':' +
          p.id +
          ':' +
          p.label +
          ':' +
          serializeLikeFlight(p.children, ctx, depth + 1, flags | 2, tag) +
          '>'
        );
      }
      return '{' + node.kind + ':' + node.value + '}';
    }
    return '?';
  }

  const sym = Symbol.for('react.transitional.element');
  const ctx = { elementSymbol: sym, prefix: 'root' };
  const tree = {
    $$typeof: sym,
    type: 'div',
    props: {
      id: 'main',
      label: 'Robin',
      children: [
        'hello',
        7,
        8,
        true,
        null,
        { kind: 'leaf', value: 42 },
        {
          $$typeof: sym,
          type: 'span',
          props: { id: 'sub', label: 'ok', children: 'done' },
        },
      ],
    },
  };
  let last = '';
  for (let i = 0; i < 150; i++) {
    last = serializeLikeFlight(tree, ctx, 0, 0, 'w11');
  }
  eq(
    last,
    '<div:main:Robin:[S:5,O:7,E:8,T,N,{leaf:42},<span:sub:ok:S:4>]>',
    'Flight-like multi-branch serializer'
  );
}

// 5. Node compat ring-buffer queues (nextTick, setImmediate) & path.posix.join 1..5-arg fast paths
if (typeof process === 'object' && process !== null && typeof process.getBuiltinModule === 'function') {
  const path = process.getBuiltinModule('node:path');
  eq(path.posix.join('/a/b', 'c', 'd.json'), '/a/b/c/d.json', 'posix.join 3-arg fast');
  eq(path.posix.join('/a/b/', '/c/', '/d.json'), '/a/b/c/d.json', 'posix.join 3-arg slashes');
  eq(path.posix.join('/a', 'b', '..', 'c.js'), '/a/c.js', 'posix.join 4-arg dotdot');
  eq(path.posix.join('/a', 'b', 'c', 'd.js'), '/a/b/c/d.js', 'posix.join 4-arg fast');
  eq(path.posix.join('', '', 'x'), 'x', 'posix.join empty prefixes');
  eq(path.posix.join('', '', '', ''), '.', 'posix.join 4 empties');

  const log = [];
  // Queue > 300 ticks across 0, 1, 2, 3, and 5 args to exercise ring-buffer growth > 256 and shrink
  for (let i = 0; i < 300; i++) {
    if (i % 5 === 0) process.nextTick(() => { log.push(i); });
    else if (i % 5 === 1) process.nextTick((x) => { log.push(x); }, i);
    else if (i % 5 === 2) process.nextTick((x, y) => { log.push(x + y); }, i, 0);
    else if (i % 5 === 3) process.nextTick((x, y, z) => { log.push(x + y + z); }, i, 0, 0);
    else process.nextTick((a, b, c, d, e) => { log.push(a + b + c + d + e); }, i, 0, 0, 0, 0);
  }
  const immCancelled = setImmediate(() => {
    throw new Error('cancelled immediate must not run');
  });
  eq(immCancelled._idleNext, null, 'Immediate.prototype._idleNext fallback');
  eq(immCancelled._idlePrev, null, 'Immediate.prototype._idlePrev fallback');
  clearImmediate(immCancelled);

  setImmediate((a, b) => {
    eq(log.length, 300, 'nextTick 300 drained in FIFO order');
    for (let i = 0; i < 300; i++) {
      if (log[i] !== i) throw new Error('nextTick order mismatch at ' + i + ': ' + log[i]);
    }
    eq(a + b, 33, 'setImmediate args');
  }, 11, 22);
}

console.log('wave11-structural-tier2-ir: ok');
