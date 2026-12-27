// Smoke regression for patterns exercised by the Wave 3A shared runtime layout trainer.
const assert = (cond, msg) => {
  if (!cond) throw new Error('assertion failed: ' + msg);
};

// 1. Polymorphic shapes, prototype chain getter, absent misses, in / Object.hasOwn.
class Base {
  constructor(id, title, flags) {
    this.kind = 'base';
    this.id = id;
    this.title = title;
    this.flags = flags;
  }
  get summary() { return this.kind + ':' + this.id; }
  describe(p) { return p + '#' + this.id; }
}
class Tagged extends Base {
  constructor(id, title, flags, badge) {
    super(id, title, flags);
    this.kind = 'tagged';
    this.badge = badge;
  }
  describe(p) { return p + '[' + this.badge + ']#' + this.id; }
}

const records = [
  { kind: 'doc', id: 1, title: 'a', flags: 5, describe(p) { return p + ':' + this.title; } },
  { kind: 'asset', id: 2, label: 'b', note: 'n', flags: 6, describe(p) { return p + ':' + this.label; } },
  { kind: 'route', id: 3, path: '/c', flags: 7, describe(p) { return p + ':' + this.path; } },
  new Base(4, 'd', 8),
  new Tagged(5, 'e', 9, 'hot'),
];

const polyAdd = (a, b) => a + b;
const polyBitAnd = (a, b) => a & b;
const sumSpread = (...xs) => {
  let s = 0;
  for (const x of xs) s += x;
  return s;
};

let total = 0;
for (const rec of records) {
  const name = rec.title ?? rec.label ?? rec.path ?? '';
  const miss = rec.deprecated ?? rec.redirect ?? '';
  assert(miss === '', 'absent optional property');
  assert(Object.hasOwn(rec, 'id'), 'hasOwn id');
  assert(!Object.hasOwn(rec, 'deprecated'), 'hasOwn absent');
  const keys = Object.keys(rec);
  let klen = 0;
  for (const k of keys) klen += k.length;
  total += sumSpread(klen, polyBitAnd(rec.flags, 0x0f), polyAdd(name, rec.id).length);
  assert(rec.describe('x').startsWith('x'), 'polymorphic describe');
}
assert(total > 0, 'polymorphic total');

// 2. Small (3), medium (6 -> 4..7 indexed), and large (20) Map & Set lookups.
const medMap = new Map([['s0', 1], ['s1', 2], ['s2', 3], ['s3', 4], ['s4', 5], ['s5', 6]]);
const medSet = new Set(['s0', 's1', 's2', 's3', 's4', 's5']);
for (let i = 0; i < 6; i++) {
  const k = 's' + i;
  assert(medMap.get(k) === i + 1, 'medMap hit');
  assert(medSet.has(k), 'medSet hit');
  assert(!medMap.has('miss_' + i), 'medMap miss');
}

// 3. Plain-target trapped and passthrough Proxies.
let reads = 0;
let writes = 0;
const trapped = new Proxy({ count: 10, label: 'ok' }, {
  get(t, k, r) { reads++; return Reflect.get(t, k, r); },
  set(t, k, v, r) { writes++; return Reflect.set(t, k, v, r); },
  has(t, k) { return Reflect.has(t, k); },
  ownKeys(t) { return Reflect.ownKeys(t); },
});
const pass = new Proxy({ count: 20, label: 'ok' }, {});
trapped.count = trapped.count + 5;
pass.count = pass.count + 2;
assert(trapped.count === 15 && reads >= 2 && writes === 1, 'trapped proxy');
assert(pass.count === 22, 'passthrough proxy');
assert('count' in trapped && !('nope' in trapped), 'trapped in');
assert('count' in pass && !('nope' in pass), 'passthrough in');
assert(Object.keys(trapped).length === 2 && Object.keys(pass).length === 2, 'proxy keys');

// 4. Multi-chunk ReadableStream.pipeTo -> WritableStream batch drain.
const chunks = [];
const rs = new ReadableStream({
  start(controller) {
    for (let i = 0; i < 70; i++) controller.enqueue('c' + i);
    controller.close();
  },
});
rs.pipeTo(new WritableStream({
  write(chunk) { chunks.push(chunk); },
})).then(() => {
  assert(chunks.length === 70 && chunks[0] === 'c0' && chunks[69] === 'c69', 'pipeTo chunks');
  console.log('wave3-runtime-layout-smoke ok');
});
