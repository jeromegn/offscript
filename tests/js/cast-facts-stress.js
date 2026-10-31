// Stress for the checks Wasmtime answers from earlier tests
// (docs/cast-elision.md): values of changing types pass through the same
// runtime and program code in loops while allocation forces collections of
// the moving GC heap between a value's type test and its later use, and
// exceptions leave and re-enter that code. Expected values are Node's.
function eq(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + String(actual) + ' !== ' + String(expected));
}

function make(seed) {
  switch (seed % 9) {
    case 0: return seed;
    case 1: return 'v' + seed;
    case 2: return { n: seed, s: 'o' + seed };
    case 3: return [seed, seed + 1, seed + 2];
    case 4: return null;
    case 5: return undefined;
    case 6: return seed % 2 === 0;
    case 7: return seed + 0.5;
    default: return function () { return seed; };
  }
}

var garbage = [];
function churn(n) {
  // Short-lived arrays, objects and strings, with a few kept alive so each
  // collection has something to move.
  for (var i = 0; i < n; i++) {
    var junk = [i, { i: i, t: 'x' + i }, String(i).repeat(3)];
    if ((i & 63) === 0) garbage[(i >> 6) & 31] = junk;
  }
}

function weigh(v) {
  if (typeof v === 'number') { churn(200); return v * 2; }
  if (typeof v === 'string') { churn(200); return v.length + v.charCodeAt(0); }
  if (v === null) return -1;
  if (v === undefined) return -2;
  if (typeof v === 'boolean') return v ? 7 : 8;
  if (typeof v === 'function') { churn(100); return v() + 1; }
  if (Array.isArray(v)) { churn(200); return v[0] + v[v.length - 1] + v.length; }
  churn(200);
  return v.n + v.s.length;
}

var total = 0;
for (var round = 0; round < 3; round++) {
  for (var i = 0; i < 400; i++) {
    var v = make(i * 7 + round);
    total += weigh(v);
    if (typeof v === 'object' && v !== null) v = make(i + 1);
    total += typeof v === 'number' ? v : 0;
  }
}
eq(total, 1900585, 'mixed loop');

// Exceptions thrown between a type check and the use that relies on it.
function risky(v, k) {
  var tag = 'none';
  try {
    if (typeof v === 'string') {
      tag = 'string';
      churn(50);
      if (k % 3 === 0) throw new Error('s' + k);
      return v.length;
    }
    if (Array.isArray(v)) {
      tag = 'array';
      if (k % 4 === 0) throw new RangeError('a' + k);
      return v.length * 10;
    }
    if (k % 5 === 0) null.missing;
    return typeof v;
  } catch (e) {
    churn(50);
    var after = typeof v === 'string' ? v.charCodeAt(0) : Array.isArray(v) ? v[0] : String(v).length;
    return tag + ':' + e.name + ':' + after;
  } finally {
    garbage[0] = tag;
  }
}
var summary = [];
for (var k = 0; k < 90; k++) summary.push(risky(make(k), k));
var joined = summary.join('|');
eq(joined.length, 782, 'exception results length');
eq(joined.slice(0, 60), 'none:TypeError:1|2|object|30|object|none:TypeError:9|boolean', 'exception results start');
var hash = 0;
for (var k = 0; k < joined.length; k++) hash = (hash * 31 + joined.charCodeAt(k)) | 0;
eq(hash, 979327475, 'exception results hash');

// Property reads and writes on objects of several shapes and primitives
// through one site, while collections move them.
var shapes = [];
for (var i = 0; i < 300; i++) {
  var o = i % 3 === 0 ? { a: i } : i % 3 === 1 ? { b: i, a: i * 2 } : Object.create({ a: -i });
  shapes.push(o);
}
var reads = 0;
for (var pass = 0; pass < 5; pass++) {
  for (var i = 0; i < shapes.length; i++) {
    var s = shapes[i];
    reads += s.a;
    if (i % 50 === 0) churn(500);
    s.c = (s.c | 0) + 1;
    reads += s.c;
  }
}
eq(reads, 153000, 'shape reads');

// Strict equality and Map keys over values that change type in place.
var map = new Map();
var values = [];
for (var i = 0; i < 500; i++) values.push(make(i));
for (var i = 0; i < values.length; i++) {
  var key = values[i];
  map.set(key, (map.get(key) | 0) + 1);
  if (i % 40 === 0) churn(300);
  values[i] = make(i + 2);
}
eq(map.size, 338, 'map keys');
var same = 0;
for (var i = 1; i < values.length; i++) if (values[i] === values[i - 1]) same++;
eq(same, 0, 'no equal neighbours');
