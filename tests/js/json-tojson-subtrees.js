// JSON.stringify's general algorithm (a toJSON or replacer on the way) has
// the runtime write each plain container below it (fs_json_stringify_at):
// the output, indentation, cycles and nesting limits must be the same.
function check(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + String(actual) + ' !== ' + String(expected));
}
function throws(f, type, label) {
  try { f(); } catch (e) { check(e instanceof type, true, label + ' (' + e + ')'); return; }
  throw new Error(label + ': no exception');
}

function Stamp(ms) { this.ms = ms; }
Stamp.prototype.toJSON = function (key) { return 'stamp ' + this.ms + ' at ' + key; };
var record = {
  id: 7, name: 'café "q"', created: new Stamp(5),
  tags: ['a', 'b'], nested: { deep: { list: [1, 2.5, -0, null, true, 'x\n'] }, empty: {}, none: [] },
  skip: undefined, fn: function () {}, history: [{ at: new Stamp(1), n: 1 }, { at: 2, n: [3] }]
};
var data = [record, { plain: [1, { a: 2 }] }, new Stamp(9)];
check(JSON.stringify(data),
  '[{"id":7,"name":"café \\"q\\"","created":"stamp 5 at created","tags":["a","b"],' +
  '"nested":{"deep":{"list":[1,2.5,0,null,true,"x\\n"]},"empty":{},"none":[]},' +
  '"history":[{"at":"stamp 1 at at","n":1},{"at":2,"n":[3]}]},{"plain":[1,{"a":2}]},"stamp 9 at 2"]',
  'plain subtrees beside toJSON');
var indented = JSON.stringify(data, null, 2);
check(indented.split('\n').length, 46, 'indented line count');
check(indented.indexOf('\n      "deep": {\n        "list": [\n          1,') > 0, true, 'indentation below a toJSON level');
check(JSON.stringify({ a: new Stamp(1), b: { c: [1, { d: 2 }] } }, null, '--'),
  '{\n--"a": "stamp 1 at a",\n--"b": {\n----"c": [\n------1,\n------{\n--------"d": 2\n------}\n----]\n--}\n}', 'string gap');

// A toJSON result is serialized without calling its own toJSON.
var outer = { toJSON: function () { return { inner: { toJSON: function () { return 'inner'; } }, list: [1] }; } };
check(JSON.stringify({ v: outer }), '{"v":{"inner":"inner","list":[1]}}', 'toJSON result with toJSON');

// Cycles through the general algorithm's levels are TypeErrors.
var cyclic = { stamp: new Stamp(1), child: {} };
cyclic.child.back = cyclic;
throws(function () { JSON.stringify(cyclic); }, TypeError, 'cycle to an ancestor');
var viaToJSON = { stamp: new Stamp(2) };
viaToJSON.self = { toJSON: function () { return viaToJSON; } };
throws(function () { JSON.stringify(viaToJSON); }, TypeError, 'cycle through toJSON');
var shared = { x: 1 };
check(JSON.stringify({ s: new Stamp(3), a: shared, b: [shared, shared] }), '{"s":"stamp 3 at s","a":{"x":1},"b":[{"x":1},{"x":1}]}', 'shared, not cyclic');

// The nesting limit counts the general algorithm's levels too.
function chain(levels, leaf) { var v = leaf; for (var i = 0; i < levels; i++) v = [v]; return v; }
var nested = chain(120, { s: new Stamp(4), more: chain(5, 1) });
check(JSON.stringify(nested).length > 0, true, 'within the limit');
throws(function () { JSON.stringify(chain(120, { s: new Stamp(4), more: chain(20, 1) })); }, RangeError, 'past the limit');

// toJSON may change what follows; later plain subtrees see the change.
var later = { a: 1 };
var mutating = { first: { toJSON: function () { later.a = 2; later.b = [3]; return 'm'; } }, second: later };
check(JSON.stringify(mutating), '{"first":"m","second":{"a":2,"b":[3]}}', 'mutation by toJSON');
var proto = { toJSON: function () { Object.prototype.toJSON = function () { return 'proto'; }; return 'p'; } };
try {
  check(JSON.stringify({ x: proto, y: { z: 1 } }), '{"x":"p","y":"proto"}', 'inherited toJSON added by toJSON');
} finally {
  delete Object.prototype.toJSON;
}
var getterAfter = { s: new Stamp(1), g: { get v() { return 'got'; } } };
check(JSON.stringify(getterAfter), '{"s":"stamp 1 at s","g":{"v":"got"}}', 'getter below a toJSON level');

// Reentrant stringify from toJSON.
var reentrant = { toJSON: function () { return JSON.stringify({ inner: [1, { s: new Stamp(6) }] }); } };
check(JSON.stringify([reentrant, { after: [1] }]), '["{\\"inner\\":[1,{\\"s\\":\\"stamp 6 at s\\"}]}",{"after":[1]}]', 'reentrant');

// Replacers still see every key.
var seen = [];
JSON.stringify({ s: new Stamp(1), o: { p: [1] } }, function (key, value) { seen.push(key); return value; });
check(seen.join(), ',s,o,p,0', 'replacer keys');
check(JSON.stringify({ s: new Stamp(1), o: { p: 1, q: 2 } }, ['o', 'q']), '{"o":{"q":2}}', 'property list');

// Prelude calls through __es.invoke: revivers, replacers, ToPrimitive.
check(JSON.stringify(JSON.parse('{"a":[1,2],"b":{"c":3}}', function (key, value) { return typeof value === 'number' ? value * 10 : value; })),
  '{"a":[10,20],"b":{"c":30}}', 'reviver');
throws(function () { JSON.parse('[1]', function () { throw new RangeError('from reviver'); }); }, RangeError, 'reviver throws');
check('' + { valueOf: function () { return 42; } }, '42', 'valueOf through ToPrimitive');
check(String({ toString: function () { return 'ts'; } }), 'ts', 'toString through ToPrimitive');
check(encodeURIComponent('a bé'), 'a%20b%C3%A9', 'URI encoding');
print('ok');
