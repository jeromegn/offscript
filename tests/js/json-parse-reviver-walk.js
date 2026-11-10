// JSON.parse with a reviver: bottom-up order, holders and string keys,
// deletion on undefined, mutation during the walk, source text, failures
// to define or delete, re-entrant calls, proxies and exceptions.
var out = [];
function P(text, reviver) { try { return JSON.parse(text, reviver); } catch (e) { return e.constructor.name + ':' + e.message; } }
var text = '{"a": [1, {"b": 2}], "c": "x", "d": {"e": null, "f": true}, "2": 0, "1": -0.5}';

var order = [];
var result = JSON.parse(text, function (key, value, context) {
  order.push(JSON.stringify(key) + (Array.isArray(this) ? '@array' : '@object') + (context && 'source' in context ? '=' + context.source : ''));
  return value;
});
out.push(order.join(' '), JSON.stringify(result));
// Deleting with undefined and replacing values.
out.push(JSON.stringify(P(text, function (k, v) {
  if (k === 'c' || k === '0') return undefined;
  if (typeof v === 'number') return v * 2;
  if (k === 'f') return 'F';
  return v;
})));
out.push(String(P('[1, 2, 3]', function (k, v) { return k === '' ? v : undefined; })), P('[1, 2, 3]', function (k, v) { return k === '' ? v.length + ':' + (1 in v) : undefined; }));
// Mutations: a later sibling, a later child, an added key, a shortened array.
out.push(JSON.stringify(P('{"a": 1, "b": {"c": 2}, "d": 3}', function (k, v) {
  if (k === 'a') { this.b = { replaced: 'yes' }; this.added = 'new'; delete this.d; }
  return v;
})));
out.push(JSON.stringify(P('[[1, 2], [3, 4], 5]', function (k, v) {
  if (k === '0' && Array.isArray(this)) this.length = 2;
  return v;
})));
var seen = [];
P('{"a": {"x": 1}, "b": 2}', function (k, v, ctx) { seen.push(k + ':' + (ctx && ctx.source !== undefined ? ctx.source : '-')); if (k === 'x') this.x = 'changed'; return v; });
out.push(seen.join(' '));
var sources = [];
P('{"n": 1.50, "s": "a\\u0041", "t": true, "z": null, "neg": -0, "big": 12345678901234567890}', function (k, v, ctx) { sources.push(k + '=' + (ctx.source === undefined ? 'none' : ctx.source)); return v; });
out.push(sources.join(' '));
var modified = [];
P('[1, 2]', function (k, v, ctx) { if (k === '0') this[1] = 2; modified.push(k + ':' + ('source' in ctx)); return v; });
out.push(modified.join(','));
// Non-configurable and frozen targets: define and delete fail silently.
out.push(JSON.stringify(P('{"a": 1, "b": 2}', function (k, v) {
  if (k === 'a') Object.defineProperty(this, 'b', { value: 'locked', writable: false, configurable: false, enumerable: true });
  if (k === 'b') return 'attempt';
  return v;
})));
out.push(JSON.stringify(P('{"a": {"x": 1, "y": 2}}', function (k, v) {
  if (k === 'x') Object.freeze(this);
  if (k === 'y') return undefined;
  return v;
})));
// Duplicate keys, __proto__ and integer-like keys.
out.push(JSON.stringify(P('{"k": 1, "k": 2, "__proto__": {"p": 1}, "10": "ten", "9": "nine"}', function (k, v) { return v; })));
var protoKeys = [];
var withProto = P('{"__proto__": 1}', function (k, v) { protoKeys.push(k); return v; });
out.push(protoKeys.join(','), Object.keys(withProto).join(','), Object.getPrototypeOf(withProto) === Object.prototype);
// Exceptions propagate; later calls work.
out.push(P('{"a": [1, 2]}', function (k, v) { if (k === '1') throw new TypeError('bad element'); return v; }), JSON.stringify(P('{"a": [1]}', function (k, v) { return v; })));
// Re-entrant JSON from the reviver.
out.push(JSON.stringify(P('{"inner": "{\\"x\\": [1, 2]}", "n": 3}', function (k, v) {
  if (k === 'inner') return JSON.parse(v, function (k2, v2) { return typeof v2 === 'number' ? v2 * 100 : v2; });
  if (k === 'n') return JSON.stringify({ n: v }, function (k3, v3) { return v3; });
  return v;
})));
// A container the reviver replaces with a proxy before it is walked.
var trapLog = [];
var proxied = P('{"a": 1, "b": {"c": 2}}', function (k, v) {
  if (k === 'a') this.b = new Proxy({ c: 3, d: 4 }, {
    ownKeys: function (t) { trapLog.push('ownKeys'); return Reflect.ownKeys(t); },
    deleteProperty: function (t, key) { trapLog.push('delete ' + key); return Reflect.deleteProperty(t, key); },
    defineProperty: function (t, key, d) { trapLog.push('define ' + key); return Reflect.defineProperty(t, key, d); }
  });
  if (k === 'd') return undefined;
  if (k === 'c') return 30;
  return v;
});
out.push(JSON.stringify(proxied), trapLog.join(','));
// Getters added by the reviver run when their turn comes.
var getterLog = [];
P('{"a": 1, "b": 2}', function (k, v) {
  if (k === 'a') Object.defineProperty(this, 'b', { get: function () { getterLog.push('get b'); return 'from getter'; }, enumerable: true, configurable: true });
  if (k === 'b') getterLog.push('revive b=' + v);
  return v;
});
out.push(getterLog.join(','));
// Large document round trip.
var big = { items: [] };
for (var i = 0; i < 300; i++) big.items.push({ id: i, name: 'n' + i, tags: ['a', 'b'], when: '2024-01-0' + (i % 9 + 1) + 'T00:00:00.000Z' });
var count = 0;
var revived = JSON.parse(JSON.stringify(big), function (k, v) { count++; if (k === 'when') return v.length; return v; });
out.push(count, revived.items[299].when, revived.items.length, revived.items[5].name);
print(out.join('\n'));
