// instanceof with constructors whose properties are compact or entries
// maps, accessors, Symbol.hasInstance, bound functions and proxies.
function show(label, value) { console.log(label + ': ' + JSON.stringify(value)); }
function A() {} function B() {} B.prototype = Object.create(A.prototype);
function C() {} C.prototype = Object.create(B.prototype);
function Z() {}
var c = new C();
show('chain', [c instanceof A, c instanceof B, c instanceof C, c instanceof Z, c instanceof Object]);
show('primitives', [1 instanceof A, 'x' instanceof Object, null instanceof Object]);
var nullProto = Object.create(null);
show('null prototype', [nullProto instanceof Object, nullProto instanceof A]);
Z.prototype = c; show('prototype replaced', [new Z() instanceof C, c instanceof Z]);
var many = function () {}; for (var i = 0; i < 30; i++) many['p' + i] = i; many.prototype = A.prototype;
show('entries map', [c instanceof many]);
var getterReads = 0; var getter = ({ m() {} }).m; Object.defineProperty(getter, 'prototype', { get: function () { getterReads++; return B.prototype; } });
try { show('accessor prototype', [c instanceof getter, getterReads]); } catch (e) { show('accessor prototype', e.constructor.name); }
var bad = function () {}; bad.prototype = 5;
try { c instanceof bad; show('primitive prototype', 'no error'); } catch (e) { show('primitive prototype', e.constructor.name); }
show('primitive prototype, primitive operand', [5 instanceof bad]);
var custom = function () {}; Object.defineProperty(custom, Symbol.hasInstance, { value: function (v) { return v === 1; } });
show('Symbol.hasInstance', [1 instanceof custom, c instanceof custom]);
var bound = C.bind(null);
show('bound', [c instanceof bound, new A() instanceof bound]);
var proxied = Object.create(new Proxy(C.prototype, {}));
show('proxy on chain', [proxied instanceof C, proxied instanceof A, proxied instanceof Z]);
class K {} class L extends K {}
show('classes', [new L() instanceof K, new K() instanceof L, L instanceof Function]);
var parentHas = function () {}; var child = function () {};
Object.setPrototypeOf(child, parentHas);
Object.defineProperty(parentHas, Symbol.hasInstance, { value: function () { return 'yes'; } });
show('inherited hasInstance', [{} instanceof child]);
try { c instanceof {}; } catch (e) { show('non-callable', e.constructor.name); }
