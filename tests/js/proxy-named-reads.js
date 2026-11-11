// Proxy creation and named reads: no trap, a trap, invariants, receivers,
// handler changes after warm-up, and the target's prototype chain.
function t(label, f) { try { console.log(label + ': ' + f()); } catch (e) { console.log(label + ': ' + e.name); } }
function reads(p, n) { var r; for (var i = 0; i < n; i++) r = p.a; return r; }
var tgt = { a: 1, b: 2, get c() { return this === tgt ? 'target' : 'receiver ' + typeof this; } };
var plain = new Proxy(tgt, {});
t('no trap', function () { return reads(plain, 50) + ' ' + plain.b + ' ' + plain.c + ' ' + plain.missing + ' ' + plain.toString.name; });
var proto = { inherited: 'from proto', get viaGetter() { return this === plain2 ? 'proxy receiver' : 'other'; } };
var plain2 = new Proxy(Object.create(proto, { own: { value: 'own', enumerable: true } }), {});
t('chain', function () { return plain2.own + ' ' + plain2.inherited + ' ' + plain2.viaGetter; });
var log = [];
var trapped = new Proxy(tgt, { get: function (target, key, receiver) { log.push(String(key)); return key === 'a' ? 10 : Reflect.get(target, key, receiver); } });
t('trap', function () { return reads(trapped, 20) + ' ' + trapped.b + ' ' + log.length + ' ' + log[0]; });
var frozen = Object.freeze({ k: 1 });
t('nonwritable invariant', function () { return new Proxy(frozen, { get: function () { return 2; } }).k; });
t('nonwritable same', function () { return new Proxy(frozen, { get: function () { return 1; } }).k; });
var acc = {}; Object.defineProperty(acc, 'g', { set: function () {}, configurable: false });
t('getterless invariant', function () { return new Proxy(acc, { get: function () { return 3; } }).g; });
t('getterless undefined', function () { return new Proxy(acc, { get: function () { return undefined; } }).g; });
var mutable = { m: 1 };
var mutating = new Proxy(mutable, { get: function (target) { Object.defineProperty(target, 'm', { value: 5, writable: false, configurable: false }); return 6; } });
t('trap makes invariant', function () { return mutating.m; });
var handler = {};
var switching = new Proxy({ a: 'target a' }, handler);
t('before trap added', function () { return reads(switching, 30); });
handler.get = function () { return 'trap a'; };
t('after trap added', function () { return reads(switching, 30); });
delete handler.get;
t('after trap removed', function () { return reads(switching, 3); });
var getterHandler = { get get() { log.push('handler get read'); return undefined; } };
log = [];
t('handler getter', function () { return new Proxy({ a: 7 }, getterHandler).a + ' ' + log.join(); });
var r = Proxy.revocable({ a: 1 }, {});
t('revoked', function () { r.revoke(); return r.proxy.a; });
t('nested', function () { return new Proxy(new Proxy({ a: 'deep' }, {}), {}).a; });
t('array target', function () { return new Proxy([1, 2, 3], {}).length; });
t('function target', function () { var f = function named() {}; return new Proxy(f, {}).name; });
function made(n) { var p; for (var i = 0; i < n; i++) p = new Proxy({ a: i }, {}); return p.a; }
t('new in loop', function () { return made(100); });
Proxy.prototype = { marker: 1 };
t('Proxy.prototype ignored', function () { return Object.getPrototypeOf(new Proxy({}, {})) === Object.prototype; });
var ctorLog = [];
Object.defineProperty(Proxy, 'prototype', { get: function () { ctorLog.push('read'); return {}; }, configurable: true });
t('prototype getter not read', function () { new Proxy({}, {}); new Proxy({}, {}); return ctorLog.length; });
t('new.target', function () { class P extends Proxy {} return 'ok'; });
t('without new', function () { return Proxy({}, {}); });
// Object.values, entries and getOwnPropertyNames on plain objects.
var o = { id: 1, type: 'a', x: 2 };
t('values', function () { return JSON.stringify(Object.values(o)) + JSON.stringify(Object.entries(o)) + JSON.stringify(Object.getOwnPropertyNames(o)); });
var withIndex = { b: 1, 2: 'two', a: 3, 1: 'one' };
t('index keys', function () { return JSON.stringify(Object.values(withIndex)) + JSON.stringify(Object.entries(withIndex)) + JSON.stringify(Object.getOwnPropertyNames(withIndex)); });
var hidden = { a: 1 }; Object.defineProperty(hidden, 'h', { value: 2, enumerable: false });
t('nonenumerable', function () { return JSON.stringify(Object.values(hidden)) + JSON.stringify(Object.getOwnPropertyNames(hidden)); });
var getters = { get g() { delete this.later; return 'g'; }, later: 'later' };
t('getter deletes', function () { return JSON.stringify(Object.values(getters)); });
var mutate = Object.values(o); mutate.push(9); t('result is fresh', function () { return Object.values(o).length + ' ' + Object.getOwnPropertyNames(o).length; });
var names = Object.getOwnPropertyNames(o); names.pop(); t('names fresh', function () { return Object.getOwnPropertyNames(o).join(); });
t('empty', function () { return Object.values({}).length + Object.entries({}).length + Object.getOwnPropertyNames({}).length; });
