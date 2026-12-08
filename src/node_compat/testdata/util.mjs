import util from 'node:util'; import u2 from 'util';
import types from 'node:util/types'; import t2 from 'util/types';
import { promisify, inspect, format } from 'node:util';
import crypto from 'node:crypto';
const p = (...a) => console.log(a.map(x => typeof x === 'bigint' ? x + 'n' : JSON.stringify(x)).join(' '));
const err = (f) => { try { f(); return 'no throw'; } catch (e) { return [e.name, e.code]; } };
p('identity', util === u2, types === t2, util.types === types, util.promisify === promisify, util.inspect === inspect, typeof util.inspect.custom, util.inspect.custom === Symbol.for('nodejs.util.inspect.custom'));
// promisify / callbackify.
function cbFn(a, b, cb) { setTimeout(() => cb(null, a + b), 1); }
function cbErr(cb) { cb(new Error('boom')); }
p('promisify', await promisify(cbFn)(2, 3), await promisify(cbErr)().catch((e) => e.message));
function custom() {} custom[promisify.custom] = () => Promise.resolve('custom!');
p('promisify.custom', await promisify(custom)(), promisify(custom) === custom[promisify.custom], promisify.custom === Symbol.for('nodejs.util.promisify.custom'));
p('promisify setTimeout', await promisify(setTimeout)(1, 'st'), await promisify(setImmediate)('si'));
p('promisify errors', err(() => promisify(1)));
const cbified = util.callbackify(async (x) => x * 2);
p('callbackify', await new Promise((r) => cbified(21, (e, v) => r([e, v]))));
const cbRej = util.callbackify(async () => { throw new Error('rej'); });
p('callbackify rejection', await new Promise((r) => cbRej((e) => r(e.message))));
const cbNull = util.callbackify(() => Promise.reject(null));
p('callbackify null', await new Promise((r) => cbNull((e) => r([e.name, e.code, e.reason]))));
// inherits / deprecate.
function Base() {} Base.prototype.hi = function () { return 'hi'; }
function Child() { Base.call(this); } util.inherits(Child, Base);
p('inherits', new Child().hi(), Child.super_ === Base, Object.getPrototypeOf(Child.prototype) === Base.prototype, err(() => util.inherits(Child, null)));
const warned = []; process.on('warning', (w) => warned.push([w.name, w.message, w.code]));
const dep = util.deprecate((x) => x + 1, 'old() is deprecated', 'DEP_TEST');
p('deprecate', dep(1), dep(2));
await new Promise((r) => setImmediate(r));
p('warnings', warned);
// format.
p('format', format('%s:%d:%i:%f:%j:%o:%O:%%', 'str', 42.5, 42.5, '1.5', { a: 1 }, [1], { b: 2 }), format('%s', 1n), format('%d', 1n), format('a', 'b', 3), format(1, 2), format('%s %s', 'only'),
  format('%c', 'css'), format('%s', Symbol('s')), format('%s', { toString() { return 'x'; } }), format('%s', null), format('%s', undefined), format('%s', -0), format('%i', 'abc'));
p('format objects', format('%s', { a: { b: { c: 1 } } }), format('%s', [1, [2, [3]]]));
p('formatWithOptions', util.formatWithOptions({ colors: true }, '%O', { a: 1 }), util.formatWithOptions({ compact: false }, { a: 1 }));
// inspect.
const circ = { name: 'c' }; circ.self = circ; circ.arr = [circ];
p('inspect circular', inspect(circ));
p('inspect depth', inspect({ a: { b: { c: { d: { e: 1 } } } } }), inspect({ a: { b: { c: 1 } } }, { depth: 0 }), inspect({ a: { b: { c: { d: 1 } } } }, { depth: Infinity }));
p('inspect colors', inspect({ s: 'str', n: 1, b: true, u: undefined, nl: null, sym: Symbol('x') }, { colors: true }));
class Custom { [inspect.custom](depth, options, insp) { return 'Custom<' + depth + ',' + (insp === inspect) + '>'; } }
p('inspect custom', inspect(new Custom()), inspect({ nested: new Custom() }));
p('inspect buffer', inspect(Buffer.from('hello')), inspect(Buffer.alloc(60)), inspect(new Uint8Array([1, 2, 3])));
p('inspect collections', inspect(new Map([['a', 1], [{ k: 1 }, [2]]])), inspect(new Set([1, 'two', [3]])), inspect(new Map()), inspect(new WeakMap()));
p('inspect date/regexp', inspect(new Date(0)), inspect(/ab+c/gi), inspect(new Date(NaN)));
const e = new TypeError('bad thing'); e.code = 'E_CODE';
// Error stacks differ (Offscript's have no frames), so only their properties.
p('inspect error', inspect(e).includes('TypeError: bad thing'), inspect(e).includes('code: \'E_CODE\''), inspect(new Error('x', { cause: 'y' })).includes("[cause]: 'y'"));
p('inspect misc', inspect('str'), inspect([1, , 3]), inspect(new Array(5)), inspect({ 'a-b': 1, b: [] }), inspect(-0), inspect(123456789n), inspect(Symbol('s')), inspect(() => {}), inspect(function named() {}), inspect(class A {}),
  inspect(Object.create(null)), inspect(new (class Foo { x = 1; })()), inspect(Promise.resolve(4)), inspect(new Proxy({ a: 1 }, {})), inspect([new Array(200).fill(1)].flat()).split('\n').length);
p('inspect strings', inspect('a\'b'), inspect("a'b\"c"), inspect('x'.repeat(5), { maxStringLength: 2 }), inspect({ long: 'y'.repeat(100) }).length, inspect(['a\nb']));
p('inspect options', inspect({ b: 1, a: 2 }, { sorted: true }), inspect([1, 2, 3, 4], { maxArrayLength: 2 }), inspect({ a: [1, 2] }, { compact: false }), inspect({ get x() { return 1; } }), inspect({ get x() { return 1; } }, { getters: true }), inspect(new Map([[1, 2]]), { showHidden: true }));
p('inspect boxed', inspect(new String('s')), inspect(new Number(1)), inspect(Object(1n)), inspect(Object(Symbol('q'))), inspect(new Boolean(false)));
p('inspect typed', inspect(new Float64Array([1.5, -0])), inspect(new ArrayBuffer(3)), inspect(new DataView(new ArrayBuffer(2))), inspect(new BigInt64Array(1)));
p('stripVTControlCharacters', util.stripVTControlCharacters('\u001b[31mred\u001b[39m'), util.stripVTControlCharacters(inspect({ a: 1 }, { colors: true })));
p('isDeepStrictEqual', util.isDeepStrictEqual({ a: [1, { b: 2 }] }, { a: [1, { b: 2 }] }), util.isDeepStrictEqual({ a: 1 }, { a: '1' }), util.isDeepStrictEqual(new Set([1]), new Set([1])), util.isDeepStrictEqual([1], { 0: 1, length: 1 }), util.isDeepStrictEqual(NaN, NaN), util.isDeepStrictEqual(new Date(1), new Date(1)), util.isDeepStrictEqual(0, -0));
p('TextEncoder', util.TextEncoder === TextEncoder, util.TextDecoder === TextDecoder, new util.TextDecoder().decode(new util.TextEncoder().encode('héllo')));
p('parseArgs', util.parseArgs({ args: ['-f', '--bar', 'b', 'pos', '--no-color', '--n=3'], options: { foo: { type: 'boolean', short: 'f' }, bar: { type: 'string' }, color: { type: 'boolean' }, n: { type: 'string', default: '1' } }, allowPositionals: true, allowNegative: true }));
p('parseArgs tokens', util.parseArgs({ args: ['-ab', '--x', '1', '--', '--y'], options: { a: { type: 'boolean', short: 'a' }, b: { type: 'boolean', short: 'b' }, x: { type: 'string', multiple: true } }, allowPositionals: true, tokens: true }).tokens.map((t) => t.kind + ':' + (t.name ?? t.value ?? '')));
p('parseArgs errors', err(() => util.parseArgs({ args: ['--unknown'], options: {} })), err(() => util.parseArgs({ args: ['pos'], options: {} })), err(() => util.parseArgs({ args: ['--s'], options: { s: { type: 'string' } } })));
p('getSystemErrorName', util.getSystemErrorName(-2), util.getSystemErrorName(-13), util.getSystemErrorName(-98), err(() => util.getSystemErrorName(1)), err(() => util.getSystemErrorName('x')));
p('misc', util.isArray([]), typeof util.toUSVString === 'function' ? util.toUSVString('a\ud800') : 'n/a', util.types.isDate(new Date()), typeof util.debuglog, typeof util.debuglog('x'), util.debuglog('x').enabled, typeof util.aborted, typeof util.styleText === 'function' ? util.styleText('red', 'x') : 'n/a');
p('getSystemErrorMap', util.getSystemErrorMap?.().get(-2));
// util.types.
const T = types;
const fn = (v) => Object.keys(T).filter((k) => typeof T[k] === 'function' && T[k](v)).sort();
p('types.keys', Object.keys(T).sort());
p('Buffer', fn(Buffer.alloc(1))); p('Uint8Array', fn(new Uint8Array(1))); p('Int8Array', fn(new Int8Array(1))); p('Uint8ClampedArray', fn(new Uint8ClampedArray(1)));
p('Float64Array', fn(new Float64Array(1))); p('BigInt64Array', fn(new BigInt64Array(1))); p('Float16Array', typeof Float16Array === 'function' ? fn(new Float16Array(1)) : 'none');
p('ArrayBuffer', fn(new ArrayBuffer(1))); p('SharedArrayBuffer', fn(new SharedArrayBuffer(1))); p('DataView', fn(new DataView(new ArrayBuffer(1))));
p('Date', fn(new Date())); p('RegExp', fn(/x/)); p('Promise', fn(Promise.resolve())); p('Map', fn(new Map())); p('Set', fn(new Set())); p('WeakMap', fn(new WeakMap())); p('WeakSet', fn(new WeakSet()));
p('Proxy Date', fn(new Proxy(new Date(), {}))); p('Proxy fn', fn(new Proxy(function () {}, {}))); p('Proxy revoked', (() => { const r = Proxy.revocable({}, {}); r.revoke(); return fn(r.proxy); })());
p('Error', fn(new Error())); p('TypeError', fn(new TypeError())); p('fake error', fn(Object.create(Error.prototype))); p('DOMException', fn(new DOMException('x')));
p('async fn', fn(async () => {})); p('generator fn', fn(function* () {})); p('async generator fn', fn(async function* () {})); p('plain fn', fn(function () {})); p('class', fn(class {}));
p('generator obj', fn((function* () {})())); p('async generator obj', fn((async function* () {})()));
p('arguments', fn((function () { return arguments; })())); p('array', fn([]));
p('boxed', fn(new String('')), fn(new Number(0)), fn(new Boolean(false)), fn(Object(Symbol())), fn(Object(1n)));
p('primitives', fn('s'), fn(1), fn(null), fn(undefined), fn(Symbol()));
p('iterators', fn(new Map().keys()), fn(new Set().values()), fn([][Symbol.iterator]()));
p('module ns', fn(types), fn(await import('node:util')));
p('KeyObject', fn(crypto.createSecretKey(Buffer.alloc(4))));
const ck = await crypto.subtle.generateKey({ name: 'HMAC', hash: 'SHA-256' }, true, ['sign']); p('CryptoKey', fn(ck));
p('fake typed', fn(Object.create(Uint8Array.prototype)), fn({ __proto__: Date.prototype }), fn({ [Symbol.toStringTag]: 'Map' }));
p('subclass', fn(new (class extends Map {})()), fn(new (class extends Uint8Array {})(1)));
