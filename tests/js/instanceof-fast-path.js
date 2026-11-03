// instanceof's common path (fs_instance_of_object) and the general one it
// falls back to: Proxies, @@hasInstance, bound functions, non-object
// prototypes, null-prototype chains and prototypes changed in between.
var log = [];
function show(label, value) { log.push(label + ': ' + value); }
function A() {}
function B() {} B.prototype = Object.create(A.prototype);
function C() {} C.prototype = Object.create(B.prototype);
var c = new C(), a = new A();
show('chain', [c instanceof C, c instanceof B, c instanceof A, c instanceof Object, a instanceof C].join());
show('null prototype', [Object.create(null) instanceof A, Object.create(null) instanceof Object].join());
var orphan = Object.create(Object.create(null));
show('null-ended chain', orphan instanceof A);
show('primitives', [1 instanceof A, 'x' instanceof Object, null instanceof A, undefined instanceof A].join());
class K1 {} class K2 extends K1 {} class K3 extends K2 {}
show('classes', [new K3() instanceof K1, new K1() instanceof K3, new K2() instanceof K2].join());
var proxied = new Proxy({}, { getPrototypeOf: function () { log.push('getPrototypeOf trap'); return A.prototype; } });
show('proxy instance', proxied instanceof A);
var level = new Proxy(Object.create(A.prototype), {});
show('proxy level', Object.create(level) instanceof A);
var ProxiedCtor = new Proxy(A, {
  get: function (target, key) { if (key === 'prototype') log.push('prototype trap'); return target[key]; }
});
show('proxy constructor', a instanceof ProxiedCtor);
function G() {}
Object.defineProperty(G, Symbol.hasInstance, { value: function (v) { log.push('hook ' + typeof v); return v === 42; } });
show('hasInstance', [42 instanceof G, a instanceof G].join());
function H() {}
var Derived = Object.setPrototypeOf(function D() {}, G);
show('inherited hasInstance', 42 instanceof Derived);
function P() {} P.prototype = 3;
try { a instanceof P; } catch (e) { show('non-object prototype', e.constructor.name); }
show('non-object prototype, primitive', 1 instanceof P);
var bound = C.bind(null);
show('bound', [c instanceof bound, a instanceof bound].join());
show('intrinsics', [[] instanceof Array, [] instanceof Object, (function () {}) instanceof Function, new Map() instanceof Map, /x/ instanceof RegExp].join());
function Late() {}
var late = new Late();
Late.prototype = {};
show('prototype replaced', late instanceof Late);
Object.setPrototypeOf(late, Late.prototype);
show('prototype set', late instanceof Late);
Object.defineProperty(H, 'prototype', { value: A.prototype });
show('redefined prototype', a instanceof H);
try { a instanceof {}; } catch (e) { show('not callable', e.constructor.name); }
var results = [];
for (var i = 0; i < 3; i++) results.push(c instanceof A, a instanceof B, orphan instanceof B);
show('repeated', results.join());
console.log(log.join('\n'));
