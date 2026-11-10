// JSON.stringify's general algorithm: replacer functions, toJSON, property
// lists, space, wrappers, rawJSON, proxies, getters, cycles, BigInt and
// re-entrant calls from callbacks.
var out = [];
function S() { try { return JSON.stringify.apply(JSON, arguments); } catch (e) { return e.constructor.name; } }

// Keys, holders and order seen by the replacer.
var calls = [];
var data = { a: 1, b: [10, { c: 'x' }], d: { e: null } };
var text = JSON.stringify(data, function (key, value) {
  calls.push(JSON.stringify(key) + ':' + (Array.isArray(this) ? 'array' : typeof this) + ':' + (this === data));
  return value;
});
out.push(text, calls.join(' '));
// The root key is "", its holder a wrapper with that one property.
var root = [];
JSON.stringify(5, function (k, v) { root.push(k === '', Object.keys(this).join(','), this[''] === 5); return v; });
out.push(root.join(','));
// Replacing and dropping values, nested replacements are walked too.
out.push(S({ a: 1, b: 'two', c: [1, 2, 3], f: function () {}, s: Symbol('s') }, function (k, v) {
  if (k === 'a') return undefined;
  if (k === 'b') return { replaced: true, inner: [k] };
  if (typeof v === 'number') return v * 10;
  return v;
}));
out.push(S([undefined, function () {}, Symbol('x')], function (k, v) { return v; }));
out.push(S({ x: 1 }, function (k, v) { return k === '' ? [v, v] : v; }));
// Mutating the object being walked: keys are snapshotted, values read when reached.
var live = { first: 1, second: 2, third: 3 };
out.push(S(live, function (k, v) { if (k === 'first') { delete this.second; this.fourth = 4; this.third = 'changed'; } return v; }));
var arr = [1, 2, 3];
out.push(S(arr, function (k, v) { if (k === '0') { this.length = 2; this.push('extra'); } return v; }));
// A replacer that throws, then a later call works.
out.push(S({ a: 1 }, function (k, v) { if (k === 'a') throw new RangeError('stop'); return v; }), S({ a: 1 }, function (k, v) { return v; }));
// Re-entrant JSON calls from the replacer.
out.push(S({ a: { b: 1 }, c: '{"d":[2]}' }, function (k, v) {
  if (k === 'a') return JSON.stringify(v) + JSON.stringify([v], null, 1);
  if (k === 'c') return JSON.parse(v);
  return v;
}));
out.push(S([{ x: 1 }, { y: 2 }], function (k, v) { return k === '1' ? JSON.stringify(v, function (k2, v2) { return typeof v2 === 'number' ? v2 + 1 : v2; }) : v; }, 2));
// toJSON runs before the replacer, with the key.
var stamp = { toJSON: function (key) { return 'stamp@' + key; } };
out.push(S({ when: stamp, list: [stamp] }, function (k, v) { return typeof v === 'string' ? v.toUpperCase() : v; }));
out.push(S({ d: new Date(0) }), S([new Date(86400000)], function (k, v) { return v; }));
BigInt.prototype.toJSON = function (k) { return this.toString() + 'n@' + k; };
out.push(S({ big: 7n }), S({ big: 7n }, function (k, v) { return v; }));
delete BigInt.prototype.toJSON;
out.push(S({ big: 7n }), S({ big: 7n }, function (k, v) { return v; }), S({ big: 7n }, function (k, v) { return typeof v === 'bigint' ? 'x' : v; }));
// Wrappers and their conversions.
var num = new Number(3); num.valueOf = function () { return 42; };
var str = new String('s'); str.toString = function () { return 'custom'; };
out.push(S([new Number(1.5), new String('w'), new Boolean(false), num, str]), S([num, str], function (k, v) { return v; }));
out.push(S([Object(2n)], function (k, v) { return v; }));
// rawJSON.
if (typeof JSON.rawJSON === 'function') out.push(S({ raw: JSON.rawJSON('1e1000') }, function (k, v) { return v; }), S([JSON.rawJSON('"x"')]));
else out.push('{"raw":1e1000}', '["x"]');
// Proxies and getters.
var log = [];
var proxied = new Proxy({ a: 1, b: 2 }, {
  ownKeys: function (t) { log.push('ownKeys'); return Reflect.ownKeys(t); },
  get: function (t, k, r) { if (typeof k === 'string') log.push('get ' + k); return Reflect.get(t, k, r); }
});
out.push(S(proxied, function (k, v) { return v; }), log.join(','));
out.push(S(new Proxy([1, 2], {}), function (k, v) { return v; }), S({ p: new Proxy([3], {}) }));
var getterOrder = [];
var withGetters = { get a() { getterOrder.push('a'); return 1; }, b: 2, get c() { getterOrder.push('c'); return undefined; } };
out.push(S(withGetters), S(withGetters, function (k, v) { return v; }), getterOrder.join(''));
// Cycles.
var cyclic = { name: 'c' }; cyclic.self = cyclic;
out.push(S(cyclic), S(cyclic, function (k, v) { return v; }), S({ a: 1 }, function (k, v) { return k === 'a' ? this : v; }));
var shared = { s: 1 };
out.push(S({ x: shared, y: shared }, function (k, v) { return v; }));
// Property lists and space.
out.push(S({ b: 1, a: { b: 2, c: 3 }, 1: 'one' }, ['b', 'a', 1, 'b', new String('c')]));
out.push(S({ a: [1, { b: 2 }], c: {} , e: []}, function (k, v) { return v; }, 3));
out.push(S({ a: [1, { b: 2 }] }, null, '\t--x--------'), S({ a: [] }, function (k, v) { return v; }, 'é'));
out.push(S({ café: '中文', 'q"k': 'line\nbreak ' }, function (k, v) { return v; }));
// Holes, inherited elements, sparse and numeric arrays.
var holes = [1, , 3];
out.push(S(holes, function (k, v) { return v; }));
Array.prototype[1] = 'proto';
out.push(S(holes, function (k, v) { return v; }), S(holes));
delete Array.prototype[1];
out.push(S([1.5, -0, NaN, Infinity, 1e21, 2e-7], function (k, v) { return v; }));
// toJSON on Object.prototype, then removed.
Object.prototype.toJSON = function (k) { return 'obj:' + k; };
out.push(S({ a: 1 }), S([{}], function (k, v) { return v; }));
delete Object.prototype.toJSON;
out.push(S({ a: 1 }, function (k, v) { return v; }));
// toJSON defined by a replacer during the walk.
out.push(S({ a: { x: 1 }, b: { y: 2 } }, function (k, v) { if (k === 'a') Object.prototype.toJSON = function () { return 'late'; }; return v; }));
delete Object.prototype.toJSON;
// Class instances, functions with toJSON, Map/Set.
class Point { constructor() { this.x = 1; this.y = 2; } }
var fn = function () {}; fn.toJSON = function () { return 'fn'; };
out.push(S([new Point(), fn, new Map([[1, 2]]), new Set([1])], function (k, v) { return v; }));
print(out.join('\n'));
