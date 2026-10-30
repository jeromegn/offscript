// app-generators: iteration protocol heavy code. Lazy collection pipelines on
// generators, tree walks with recursive yield*, classes implementing
// Symbol.iterator, built-in iterables (Map/Set/String/typed arrays/entries()),
// spread/destructuring/Array.from consuming them, early-exit iterator
// closing, and generators used as coroutines (a saga-style runner and a
// push-parser driven with next(value)).
var __bench = (function () {
  function mix(h, x) { return Math.imul(h ^ (x | 0), 16777619) >>> 0; }

  // ---- generator toolbox
  function* range(a, b, step) { step = step || 1; for (var i = a; i < b; i += step) yield i; }
  function* map(it, f) { for (const x of it) yield f(x); }
  function* filter(it, p) { for (const x of it) if (p(x)) yield x; }
  function* take(it, n) { if (n <= 0) return; for (const x of it) { yield x; if (--n <= 0) return; } }
  function* drop(it, n) { for (const x of it) { if (n > 0) n--; else yield x; } }
  function* zip(a, b) { const ia = a[Symbol.iterator](), ib = b[Symbol.iterator](); for (;;) { const x = ia.next(), y = ib.next(); if (x.done || y.done) return; yield [x.value, y.value]; } }
  function* chunk(it, n) { let buf = []; for (const x of it) { buf.push(x); if (buf.length === n) { yield buf; buf = []; } } if (buf.length) yield buf; }
  function* flatten(it) { for (const x of it) { if (x != null && typeof x !== 'string' && typeof x[Symbol.iterator] === 'function') yield* flatten(x); else yield x; } }
  function* scan(it, f, acc) { for (const x of it) yield (acc = f(acc, x)); }
  function* fib() { let a = 0, b = 1; for (;;) { yield a; [a, b] = [b, a + b]; } }
  function* primes() {
    const found = [];
    for (let n = 2; ; n++) {
      let ok = true;
      for (let i = 0; i < found.length && found[i] * found[i] <= n; i++) if (n % found[i] === 0) { ok = false; break; }
      if (ok) { found.push(n); yield n; }
    }
  }
  function* permutations(arr, n = arr.length) {
    if (n <= 1) { yield arr.slice(); return; }
    for (let i = 0; i < n; i++) {
      yield* permutations(arr, n - 1);
      const j = n % 2 ? 0 : i;
      [arr[n - 1], arr[j]] = [arr[j], arr[n - 1]];
    }
  }
  class Lazy {
    constructor(it) { this.it = it; }
    static of(iterable) { return new Lazy(iterable); }
    [Symbol.iterator]() { return this.it[Symbol.iterator](); }
    map(f) { return new Lazy(map(this.it, f)); }
    filter(p) { return new Lazy(filter(this.it, p)); }
    take(n) { return new Lazy(take(this.it, n)); }
    chunk(n) { return new Lazy(chunk(this.it, n)); }
    reduce(f, acc) { for (const x of this.it) acc = f(acc, x); return acc; }
    toArray() { return [...this.it]; }
  }

  // ---- classes with Symbol.iterator
  class Tree {
    constructor(v, l, r) { this.v = v; this.l = l || null; this.r = r || null; }
    static build(lo, hi) { if (lo >= hi) return null; const mid = (lo + hi) >> 1; return new Tree(mid, Tree.build(lo, mid), Tree.build(mid + 1, hi)); }
    *[Symbol.iterator]() { if (this.l) yield* this.l; yield this.v; if (this.r) yield* this.r; }
    *preorder() { yield this.v; if (this.l) yield* this.l.preorder(); if (this.r) yield* this.r.preorder(); }
    *levels() { let level = [this]; while (level.length) { yield level.map(n => n.v); level = level.flatMap(n => [n.l, n.r].filter(Boolean)); } }
  }
  class Matrix {
    constructor(rows, cols, f) { this.rows = rows; this.cols = cols; this.data = Array.from({ length: rows * cols }, (_, i) => f(Math.floor(i / cols), i % cols)); }
    *rowsIter() { for (let r = 0; r < this.rows; r++) yield this.data.slice(r * this.cols, (r + 1) * this.cols); }
    *[Symbol.iterator]() { for (const row of this.rowsIter()) yield* row; }
    transposed() { return new Matrix(this.cols, this.rows, (r, c) => this.data[c * this.cols + r]); }
  }
  // hand-written iterator with return() to observe iterator closing
  function closableCounter(n, log) {
    return {
      [Symbol.iterator]() { let i = 0; return { next() { return i < n ? { value: i++, done: false } : { value: undefined, done: true }; }, return(v) { log.closed++; return { value: v, done: true }; } }; }
    };
  }

  // ---- coroutines
  function* saga(input) {
    let total = 0;
    for (const cmd of input) {
      const r = yield { type: cmd % 3 === 0 ? 'call' : cmd % 3 === 1 ? 'put' : 'select', arg: cmd };
      total += r | 0;
    }
    return total;
  }
  function runSaga(gen) {
    let r = gen.next(), n = 0;
    while (!r.done) { const fx = r.value; r = gen.next(fx.type === 'call' ? fx.arg * 2 : fx.type === 'put' ? 1 : n++ % 5); }
    return r.value;
  }
  function* lineParser() {
    let line = '', lines = 0, words = 0;
    try {
      for (;;) {
        const chunkText = yield { lines, words };
        for (const ch of chunkText) {
          if (ch === '\n') { lines++; if (line.trim()) words += line.trim().split(' ').length; line = ''; } else line += ch;
        }
      }
    } finally { words += 1000; }
  }

  var tree, matrix, text, map1, set1;

  return {
    setup: function () {
      tree = Tree.build(0, 6000);
      matrix = new Matrix(60, 50, (r, c) => r * c % 17);
      text = 'naïve café \u{1F600} text \u{1F680} ünïcode '.repeat(40);
      map1 = new Map(); set1 = new Set();
      for (let i = 0; i < 2000; i++) { map1.set('k' + i, i); set1.add(i * 3 % 1001); }
    },
    run: function () {
      const out = {};
      // 1. lazy pipelines
      const pl = Lazy.of(range(0, 1e9)).map(x => x * 3).filter(x => x % 2 === 0).take(8000).chunk(8).map(c => c.reduce((a, b) => a + b, 0));
      const sums = pl.toArray();
      const fibs = [...take(fib(), 40)], ps = [...take(primes(), 400)];
      const running = [...scan(take(range(1, 1e6), 6000), (a, x) => (a + x * x) % 10007, 0)];
      const zipped = [...zip(range(0, 4000), map(range(0, 1e6), x => x * 2))].reduce((a, [x, y]) => a + x * y, 0);
      out.pipe = [sums.length, sums[0], sums[sums.length - 1], fibs[39], ps[399], running[5999], zipped, [...drop(take(range(0, 100), 20), 15)].join('/')].join(',');

      // 2. trees and recursive yield*
      let inorder = 0, count = 0;
      for (const v of tree) { inorder = mix(inorder, v); count++; }
      const pre = [...tree.preorder()], levels = [...tree.levels()];
      out.tree = [count, inorder, pre.length, pre[1], levels.length, levels[levels.length - 1].length, levels[levels.length - 1].slice(0, 6).join('.')].join(',');

      // 3. permutations and flatten
      let permHash = 0, permCount = 0;
      for (const p of permutations([1, 2, 3, 4, 5, 6, 7])) { permHash = mix(permHash, p[0] * 7 + p[6]); permCount++; }
      const nested = [1, [2, [3, [4, ['five', 6]]], 7], [[[8]]], 'str', 9];
      const flat = [...flatten(nested)];
      out.perm = [permCount, permHash, flat.join(',')].join(',');

      // 4. built-in iterables and spread / from / destructuring
      let keysLen = 0, valSum = 0, entrySum = 0;
      for (const [k, v] of map1) { keysLen += k.length; valSum += v; }
      for (const [i, v] of [...set1].entries()) entrySum += i ^ v;
      const codepoints = [...text].length, units = text.length;
      const chars = Array.from(text, c => c.codePointAt(0) > 0xffff ? 1 : 0).reduce((a, b) => a + b, 0);
      const m2 = new Map(map(map1.entries(), ([k, v]) => [k.toUpperCase(), v * 2])), s2 = new Set(map(set1, x => x % 100));
      const obj = Object.fromEntries(take(map1, 50)), u8 = Uint8Array.from(take(range(0, 1000), 300), x => x & 255);
      const [first, second, ...others] = map1.keys(), [p, q = 5, , r = 9] = range(10, 13);
      let sw = [1, 2]; for (let i = 0; i < 1001; i++) sw = [sw[1], sw[0]];
      out.builtin = [keysLen, valSum, entrySum, codepoints, units, chars, m2.size, s2.size, Object.keys(obj).length, u8.length, first, second, others.length, p, q, r, sw.join('')].join(',');

      // 5. matrix iteration and class iterators
      let msum = 0;
      for (const v of matrix) msum += v;
      const rowsSum = [...matrix.rowsIter()].map(r => r.reduce((a, b) => a + b, 0)), tr = matrix.transposed();
      out.matrix = [msum, rowsSum[59], [...tr].slice(0, 6).join(''), Math.max(...rowsSum), Math.min(...matrix.data.slice(0, 2000))].join(',');

      // 6. iterator closing: break/return/destructuring/spread of partial iterators
      const log = { closed: 0 };
      for (let i = 0; i < 300; i++) {
        for (const x of closableCounter(10, log)) if (x === 3) break;
        const [a] = closableCounter(5, log);
        const [b, c] = closableCounter(2, log);
        (function () { for (const x of closableCounter(5, log)) return x; })();
        try { for (const x of closableCounter(5, log)) throw new Error('stop'); } catch (e) { /* closed */ }
      }
      out.closing = log.closed;

      // 7. coroutines
      let saga1 = 0;
      for (let i = 0; i < 80; i++) saga1 += runSaga(saga(Array.from({ length: 100 }, (_, j) => i + j)));
      const parser = lineParser();
      parser.next();
      const sample = 'alpha beta\ngamma delta epsilon\n\n  zeta  eta\npartial';
      let state;
      for (let i = 0; i < 300; i++) state = parser.next(sample + '\n').value;
      const closedAt = parser.return(77);
      out.coro = [saga1, state.lines, state.words, closedAt.done, closedAt.value].join(',');
      return out;
    },
    check: function (o) { return [o.pipe, o.tree, o.perm, o.builtin, o.matrix, o.closing, o.coro].join('|'); }
  };
})();
