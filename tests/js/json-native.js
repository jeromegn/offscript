// JSON.parse and JSON.stringify in the runtime (docs/json.md): the native
// parser and the plain-data stringify path, and the cases that must leave
// the plain path for the general algorithm with identical results.
function check(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': expected ' + expected + ', got ' + actual);
}
function throwsName(fn, name, label) {
  try { fn(); } catch (e) { check(e.name, name, label); return; }
  throw new Error(label + ': no exception');
}
var S = JSON.stringify, P = JSON.parse;

// Parsing: values, whitespace, numbers and strings in both string layouts.
check(S(P(' \t\n\r[ 1 , -0 , 1.5e3 , -2.25E-2 , 0.1 , 1e400 , -1e-400 , 0e5 , -0.0e-7 ] ')), '[1,0,1500,-0.0225,0.1,null,0,0,0]', 'numbers');
check(1 / P('-0'), -Infinity, '-0');
check(1 / P('-0.0e-7'), -Infinity, '-0 with exponent');
check(1 / P('[-0]')[0], -Infinity, '-0 element');
check(P('123456789012345678901234567890'), 1.2345678901234568e+29, 'long integer');
check(P('0.1234567890123456789012'), 0.12345678901234568, 'long fraction');
check(P('1.7976931348623157e308'), 1.7976931348623157e308, 'max');
check(P('2.2250738585072014e-308'), 2.2250738585072014e-308, 'min normal');
check(P('5e-324'), 5e-324, 'min subnormal');
check(P('9007199254740993'), 9007199254740992, 'ties to even');
check(P('1e22'), 1e22, '1e22');
check(P('1e23'), 1e23, '1e23');
check(P('"caf\\u00e9 \\n \\"q\\" \\\\ \\/ \\b\\f\\r\\t"'), 'caf\u00e9 \n "q" \\ / \b\f\r\t', 'escapes');
check(P('"\\uD83D\\uDE00"'), '\ud83d\ude00', 'escaped pair');
check(P('"\\ud800"').charCodeAt(0), 0xd800, 'lone surrogate escape');
check(P('"\u4e2d\u6587"'), '\u4e2d\u6587', 'two-byte source');
check(P('["\u00e9", "x\u4e2d", {"\u00e9\u4e2d": "\ud83d\ude00"}]')[2]['\u00e9\u4e2d'], '\ud83d\ude00', 'two-byte members');
check(P('{"a\\u0062c": 1}').abc, 1, 'escaped key');
var long = 'x'.repeat(100);
check(P('["' + long + '", "' + long + '"]')[1], long, 'long strings');
check(P('"' + long + '"'), long, 'long top-level string');

// Objects: duplicates, integer keys, __proto__, dynamic keys, many members.
var o = P('{"b": 1, "2": "two", "a": 2, "1": "one", "b": 3, "__proto__": {"x": 1}}');
check(Object.keys(o).join(), '1,2,b,a,__proto__', 'key order');
check(o.b, 3, 'duplicate keeps last value');
check(Object.getPrototypeOf(o), Object.prototype, '__proto__ is an own property');
check(o.__proto__.x, 1, '__proto__ value');
check(Object.getOwnPropertyDescriptor(o, '__proto__').enumerable, true, '__proto__ descriptor');
var many = {};
for (var i = 0; i < 40; i++) many['k' + (i * 7919 % 1000)] = i;
var manyText = S(many).replace('}', ',"k0":"dup","999":9,"0":0}');
var parsedMany = P(manyText);
check(parsedMany.k0, 'dup', 'large object duplicate');
check(Object.keys(parsedMany)[0], '0', 'large object index keys first');
check(Object.keys(parsedMany).length, 42, 'large object size');
check(Object.keys(parsedMany).join(), ['0', '999'].concat(Object.keys(many)).join(), 'large object order');
check(S(parsedMany), '{"0":0,"999":9,' + S(many).slice(1).replace('"k0":0,', '"k0":"dup",'), 'large object stringify');
var records = [];
for (var r = 0; r < 50; r++) records.push({ id: r, name: 'n' + r, dynamicKey_z9: r % 2 === 0, nested: { deep: [r] } });
check(S(P(S(records))), S(records), 'records round trip');
var arr = P('[1, [2, [3, []]], {}]');
check(Array.isArray(arr[1]) && arr.length === 3 && arr[1][1][1].length === 0, true, 'nested arrays');
arr.push(4);
check(arr.length, 4, 'parsed array grows');
check(Object.keys(P('{}')).length, 0, 'empty object');

// Errors.
var bad = ['', ' ', '{', '[1,]', '{"a" 1}', '{"a":1,}', 'tru', 'nul', '01', '1.', '-', '1e', '+1', '.5', '"abc', '"\u0001"', '"\\x"', '"\\u12G4"', '[1 2]', '{a:1}', "'a'", '1 2', 'NaN', '[', '{"a":'];
for (var b = 0; b < bad.length; b++) throwsName(function () { P(bad[b]); }, 'SyntaxError', 'bad ' + JSON.stringify(bad[b]));
var deep = '';
for (var d = 0; d < 128; d++) deep += '[';
throwsName(function () { P(deep + '0' + deep.replace(/\[/g, ']')); }, 'RangeError', 'nesting limit');
check(P(deep.slice(1) + deep.slice(1).replace(/\[/g, ']')).length, 1, '127 levels');

// Revivers: order, deletions, source text, holders.
var calls = [];
var revived = P('{"a": [1, {"b": 2}], "c": "x", "d": 3}', function (key, value, context) {
  calls.push(key + '=' + (context && 'source' in context ? context.source : '-'));
  if (key === 'd') return undefined;
  if (key === 'b') return value * 10;
  return value;
});
check(calls.join(' '), '0=1 b=2 1=- a=- c="x" d=3 =-', 'reviver order and sources');
check(S(revived), '{"a":[1,{"b":20}],"c":"x"}', 'reviver deletes and replaces');
check(P('{"a": 1.50}', function (k, v, ctx) { return k === 'a' ? ctx.source : v; }).a, '1.50', 'number source');
check(P('[1, 2]', function (k, v) { if (k === '0') this[1] = 'changed'; return v; })[1], 'changed', 'reviver sees mutation');
var revivedDuplicate = P('{"a": 1, "a": 2}', function (k, v, ctx) { return k === 'a' ? ctx.source : v; });
check(revivedDuplicate.a, '2', 'duplicate source');

// Stringify: plain data.
check(S({ a: [1, 'x', null, undefined, function () {}, true, false], b: undefined, c: Symbol('s'), e: { f: -0, g: 1e21, h: 0.1, i: NaN, j: -Infinity, k: 123456789, l: -42, m: 2 ** 53, n: 1.5e-7 } }),
  '{"a":[1,"x",null,null,null,true,false],"e":{"f":0,"g":1e+21,"h":0.1,"i":null,"j":null,"k":123456789,"l":-42,"m":9007199254740992,"n":1.5e-7}}', 'plain data');
check(S('\ud83d\ude00\ud800 \udc00x\u2028\u00e9\u001f\u0000"\\'), '"\ud83d\ude00\\ud800 \\udc00x\u2028\u00e9\\u001f\\u0000\\"\\\\"', 'lone surrogates and escapes');
check(S(['\u4e2d', 'a']), '["\u4e2d","a"]', 'two-byte output');
check(S({ '\u4e2d': '\ud800' }), '{"\u4e2d":"\\ud800"}', 'two-byte key');
check(S(undefined), undefined, 'undefined');
check(S(function () {}), undefined, 'function');
check(S(Symbol()), undefined, 'symbol');
check(S(null), 'null', 'null');
check(S('s'), '"s"', 'string');
check(S([undefined]), '[null]', 'undefined element');
check(S([, 1]), '[null,1]', 'hole');
check(S(Object.create(null)), '{}', 'null prototype');
var ordered = {}; ordered.z = 1; ordered[10] = 'b'; ordered.y = 2; ordered[2] = 'a';
check(S(ordered), '{"2":"a","10":"b","z":1,"y":2}', 'integer keys first');
var dict = {}; for (var q = 0; q < 30; q++) dict['key-' + q] = q;
delete dict['key-3'];
check(S(dict).indexOf('"key-3"'), -1, 'deleted key');
check(S(dict).slice(0, 22), '{"key-0":0,"key-1":1,"', 'dictionary order');
function Point(x, y) { this.x = x; this.y = y; }
Point.prototype.norm = function () { return 0; };
check(S([new Point(1, 2), new Point(3, 4)]), '[{"x":1,"y":2},{"x":3,"y":4}]', 'class instances');
var hidden = { a: 1 }; Object.defineProperty(hidden, 'b', { value: 2, enumerable: false });
check(S(hidden), '{"a":1}', 'non-enumerable');
var sym = { a: 1 }; sym[Symbol('k')] = 2;
check(S(sym), '{"a":1}', 'symbol key');
check(S(Object.freeze([1, 2])), '[1,2]', 'frozen array');
var extra = [1, 2]; extra.foo = 'bar';
check(S(extra), '[1,2]', 'array with named property');

// Indentation.
check(S([1, { a: 2, b: [] }, {}], null, 2), '[\n  1,\n  {\n    "a": 2,\n    "b": []\n  },\n  {}\n]', 'indent 2');
check(S({ a: 1, b: [1] }, null, '\u4e2d-'), '{\n\u4e2d-"a": 1,\n\u4e2d-"b": [\n\u4e2d-\u4e2d-1\n\u4e2d-]\n}', 'two-byte gap');
check(S({ a: 1 }, null, 20), '{\n          "a": 1\n}', 'gap clamped to 10');
check(S({ a: 1 }, null, 'abcdefghijklm'), '{\nabcdefghij"a": 1\n}', 'gap string clamped');
check(S({ a: undefined, b: 1 }, null, 1), '{\n "b": 1\n}', 'skipped first member');

// Cases that run user code or throw take the general algorithm.
check(S({ d: new Date(0) }), '{"d":"1970-01-01T00:00:00.000Z"}', 'Date');
check(S({ toJSON: function (k) { return 'key:' + k; } }), '"key:"', 'own toJSON');
check(S([{ toJSON: function (k) { return k; } }]), '["0"]', 'toJSON key');
function Wrapped() {}
Wrapped.prototype.toJSON = function () { return 'wrapped'; };
check(S({ w: new Wrapped() }), '{"w":"wrapped"}', 'inherited toJSON');
var getterCalls = 0;
check(S({ get g() { getterCalls++; return 'got'; }, h: 1 }), '{"g":"got","h":1}', 'getter');
check(getterCalls, 1, 'getter called once');
check(S([new Number(1), new String('s'), new Boolean(false), Object(Symbol())]), '[1,"s",false,{}]', 'wrappers');
check(S({ r: JSON.rawJSON('1e3') }), '{"r":1e3}', 'rawJSON');
var proxied = new Proxy({ a: 1, b: 2 }, { get: function (t, k) { return k === 'b' ? 'trapped' : t[k]; } });
check(S({ p: proxied }), '{"p":{"a":1,"b":"trapped"}}', 'object proxy');
var arrayProxy = new Proxy([], { get: function (t, k) { if (k === 'length') return 2; return Number(k); } });
check(S([[arrayProxy]]), '[[[0,1]]]', 'array proxy');
var fn = function () {}; fn.toJSON = function () { return 'fn'; };
check(S([fn]), '["fn"]', 'function with toJSON');
throwsName(function () { S({ a: 1n }); }, 'TypeError', 'BigInt');
BigInt.prototype.toJSON = function () { return this.toString(); };
check(S({ a: 2n }), '{"a":"2"}', 'BigInt toJSON');
delete BigInt.prototype.toJSON;
var cycle = { a: [] }; cycle.a.push(cycle);
throwsName(function () { S(cycle); }, 'TypeError', 'cycle');
var nested = [];
for (var n = 0, cur = nested; n < 140; n++) { var next = []; cur.push(next); cur = next; }
throwsName(function () { S(nested); }, 'RangeError', 'stringify nesting limit');
check(S({ a: [1, 2], b: 'x' }, ['b']), '{"b":"x"}', 'replacer list');
check(S({ a: 1, b: 2 }, function (k, v) { return k === 'a' ? undefined : v; }), '{"b":2}', 'replacer function');
Object.prototype.toJSON = function () { return 'everywhere'; };
check(S({ a: 1 }), '"everywhere"', 'Object.prototype.toJSON');
delete Object.prototype.toJSON;
check(S({ a: 1 }), '{"a":1}', 'Object.prototype.toJSON removed');
Array.prototype[1] = 'inherited';
check(S([0, , 2]), '[0,"inherited",2]', 'hole reads the prototype');
delete Array.prototype[1];
check(S([0, , 2]), '[0,null,2]', 'hole after delete');
console.log('ok');
