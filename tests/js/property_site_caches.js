// Property read and store sites cache slots, entry indices and prototype
// holders (src/lookups.rs, docs/property-sites.md). Each check runs a site
// many times, then changes what it reads so that a stale cache would return
// the old answer.
function check(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': expected ' + expected + ', got ' + actual);
}
function repeat(n, f) { var r; for (var i = 0; i < n; i++) r = f(i); return r; }

// length of strings and Arrays at a site that also sees objects.
function len(x) { return x.length; }
check(repeat(50, function () { return len('abc'); }), 3, 'string length');
check(repeat(50, function () { return len([1, 2]); }), 2, 'array length');
check(len({ length: 7 }), 7, 'object length');
var grow = [1]; repeat(20, function (i) { grow.push(i); return len(grow); });
check(len(grow), 21, 'array length after push');
check(len(new String('abcd')), 4, 'String object length');

// Own properties of dictionary objects (more than 64 keys, accessors).
var big = {};
for (var k = 0; k < 80; k++) big['k' + k] = k;
function readK40(o) { return o.k40; }
check(repeat(50, function () { return readK40(big); }), 40, 'dictionary own');
delete big.k10;
check(readK40(big), 40, 'dictionary own after an earlier key moved');
delete big.k40;
check(readK40(big), undefined, 'dictionary own after delete');
big.k40 = 'again';
check(readK40(big), 'again', 'dictionary own re-added');
Object.defineProperty(big, 'k40', { get: function () { return 'getter'; }, configurable: true });
check(readK40(big), 'getter', 'dictionary own accessor');
var protoHolder = { k40: 'inherited' };
var child = Object.create(protoHolder);
for (var k2 = 0; k2 < 70; k2++) child['c' + k2] = k2;
check(repeat(20, function () { return readK40(child); }), 'inherited', 'dictionary receiver, inherited');
child.k40 = 'own';
check(readK40(child), 'own', 'dictionary receiver gains the name');
check(repeat(20, function () { return Math.PI; }), Math.PI, 'Math.PI');
var savedPI = Math.PI;
function mathFloor(x) { return Math.floor(x); }
check(repeat(30, function () { return mathFloor(2.5); }), 2, 'Math.floor');
var realFloor = Math.floor;
Math.floor = function () { return 'replaced'; };
check(mathFloor(2.5), 'replaced', 'replaced Math.floor');
Math.floor = realFloor;
var withGetter = { get v() { return 'g'; }, w: 1 };
function readV(o) { return o.v; }
check(repeat(20, function () { return readV(withGetter); }), 'g', 'getter on a dictionary');

// Functions: own properties and inherited methods (call, apply).
function F() {}
F.prototype.m = function () { return 'm'; };
F.helper = function () { return 'helper'; };
function readPrototype(f) { return f.prototype; }
var fp = F.prototype;
check(repeat(30, function () { return readPrototype(F); }), fp, 'F.prototype');
F.prototype = { replaced: true };
check(readPrototype(F).replaced, true, 'replaced F.prototype');
function callHelper(f) { return f.helper(); }
check(repeat(30, function () { return callHelper(F); }), 'helper', 'static method');
delete F.helper;
F.helper = function () { return 'helper2'; };
check(callHelper(F), 'helper2', 'static method re-added');
function callIt(f, x) { return f.call(null, x); }
function identity(x) { return x; }
check(repeat(30, function (i) { return callIt(identity, i); }), 29, 'f.call');
identity.call = function () { return 'own call'; };
check(callIt(identity, 1), 'own call', 'own call shadows Function.prototype.call');
function other(x) { return x * 2; }
check(callIt(other, 4), 8, 'f.call on another function');
var savedCall = Function.prototype.call;
Function.prototype.call = function () { return 'patched'; };
check(callIt(other, 4), 'patched', 'patched Function.prototype.call');
Function.prototype.call = savedCall;
check(callIt(other, 4), 8, 'restored Function.prototype.call');
function readName(f) { return f.name; }
check(repeat(10, function () { return readName(other); }), 'other', 'function name');
check(readName(function named() {}), 'named', 'another function name');
function readLength(f) { return f.length; }
check(readLength(callIt), 2, 'function length');

// Inherited reads that the site cannot record keep the complete lookup.
var proxied = Object.create(new Proxy({}, { get: function (t, key) { return 'trap:' + String(key); } }));
function readQ(o) { return o.q; }
check(repeat(10, function () { return readQ(proxied); }), 'trap:q', 'Proxy prototype');

// Methods several prototypes up, through dictionary prototypes (class
// prototypes hold non-enumerable methods).
class A { a() { return 'A.a'; } get g() { return 'A.g:' + this.tag; } }
class B extends A { b() { return 'B.b'; } }
class C extends B { c() { return 'C.c'; } }
class D extends C {}
function callA(o) { return o.a(); }
function readG(o) { return o.g; }
function readMissing(o) { return o.missing; }
var d = new D(); d.tag = 'd';
check(repeat(30, function () { return callA(d); }), 'A.a', 'method three levels up');
check(repeat(30, function () { return readG(d); }), 'A.g:d', 'getter three levels up');
check(repeat(30, function () { return readMissing(d); }), undefined, 'absent name');
C.prototype.a = function () { return 'C.a'; };
check(callA(d), 'C.a', 'shadowed in an intermediate prototype');
delete C.prototype.a;
check(callA(d), 'A.a', 'shadowing method deleted');
B.prototype.missing = 'now present';
check(readMissing(d), 'now present', 'absent name added to a prototype');
delete B.prototype.missing;
check(readMissing(d), undefined, 'absent again');
Object.prototype.missing = 'on Object.prototype';
check(readMissing(d), 'on Object.prototype', 'absent name added to Object.prototype');
delete Object.prototype.missing;
check(readMissing(d), undefined, 'absent after deleting from Object.prototype');
var other = { tag: 'x' };
Object.setPrototypeOf(other, Object.prototype);
// The same shape as d's own keys, with another prototype.
var e = Object.create({ a: function () { return 'other proto'; }, missing: 'mine' });
e.tag = 'e';
check(callA(e), 'other proto', 'same shape, another prototype');
check(readMissing(e), 'mine', 'same shape, another prototype, absent elsewhere');
check(callA(d), 'A.a', 'back to the first receiver');
Object.setPrototypeOf(C.prototype, { a: function () { return 'swapped'; } });
check(callA(d), 'swapped', 'intermediate prototype replaced');
Object.setPrototypeOf(C.prototype, B.prototype);
check(callA(d), 'A.a', 'intermediate prototype restored');
Object.defineProperty(B.prototype, 'a', { get: function () { return function () { return 'via getter'; }; }, configurable: true });
check(callA(d), 'via getter', 'intermediate accessor');
delete B.prototype.a;
check(callA(d), 'A.a', 'intermediate accessor deleted');
var proxyLevel = Object.create(new Proxy(Object.create(A.prototype), {
  get: function (t, key, receiver) { return key === 'a' ? function () { return 'proxy'; } : Reflect.get(t, key, receiver); }
}));
proxyLevel.tag = 'p';
check(callA(proxyLevel), 'proxy', 'Proxy in the chain');

// Stores that add a property, with prototypes that later intercept them.
function Point(x, y) { this.x = x; this.y = y; }
function addZ(o, v) { o.z = v; return o; }
var points = repeat(30, function (i) { return addZ(new Point(i, i), i); });
check(points.z, 29, 'added property');
check(Object.keys(points).join(), 'x,y,z', 'added property order');
var log = [];
Object.defineProperty(Point.prototype, 'z', { set: function (v) { log.push(v); }, configurable: true });
var p2 = addZ(new Point(1, 2), 'setter');
check(log.join(), 'setter', 'setter added to the prototype intercepts the add');
check(Object.prototype.hasOwnProperty.call(p2, 'z'), false, 'no own property after the setter');
delete Point.prototype.z;
check(addZ(new Point(1, 2), 'own').z, 'own', 'add after the setter is deleted');
Object.defineProperty(Object.prototype, 'z', { value: 'read-only', writable: false, configurable: true });
var p3 = addZ(new Point(1, 2), 'blocked');
check(p3.z, 'read-only', 'read-only inherited property blocks the add');
delete Object.prototype.z;
var sealed = Object.preventExtensions(new Point(1, 2));
addZ(sealed, 'nope');
check(sealed.z, undefined, 'non-extensible receiver');
check(addZ(new Point(3, 4), 'fine').z, 'fine', 'add again after all that');
(function () {
  'use strict';
  var frozen = Object.freeze(new Point(1, 2));
  var threw = false;
  try { frozen.z = 1; } catch (error) { threw = error instanceof TypeError; }
  check(threw, true, 'strict add to a frozen object throws');
})();
var withProto = Object.create(new Point(0, 0));
function addW(o, v) { o.w = v; return o; }
repeat(20, function () { return addW(Object.create(withProto), 1); });
Object.defineProperty(withProto, 'w', { set: function () { log.push('w'); }, configurable: true });
addW(Object.create(withProto), 2);
check(log[log.length - 1], 'w', 'setter added to a compact prototype');
// A prototype that gains the name as a data property: the add still makes an own property.
function addV(o, v) { o.v = v; return o; }
repeat(20, function () { return addV(new Point(0, 0), 1); });
Point.prototype.v = 'proto';
var pv = addV(new Point(0, 0), 'own v');
check(pv.v, 'own v', 'writable inherited data property is shadowed');
check(Point.prototype.v, 'proto', 'prototype keeps its value');

// Dictionary stores through the entry hint.
var dict = {};
for (var k3 = 0; k3 < 70; k3++) dict['d' + k3] = k3;
function storeD5(o, v) { o.d5 = v; }
repeat(20, function (i) { storeD5(dict, i); });
check(dict.d5, 19, 'dictionary store');
Object.defineProperty(dict, 'd5', { writable: false });
storeD5(dict, 'blocked');
check(dict.d5, 19, 'read-only dictionary property');
Object.defineProperty(dict, 'd5', { set: function (v) { log.push('d5=' + v); }, configurable: true });
storeD5(dict, 'set');
check(log[log.length - 1], 'd5=set', 'dictionary setter');

// Keyed reads and stores with string keys, and hasOwnProperty.
var keyed = { alpha: 1, beta: 2 };
var keyNames = ['alpha', 'beta', 'gam' + 'ma', '0', '__proto__', 'toString'];
function readKey(o, k) { return o[k]; }
function writeKey(o, k, v) { o[k] = v; return o; }
check(repeat(10, function () { return readKey(keyed, keyNames[0]); }), 1, 'keyed read, literal key');
check(readKey(keyed, 'be' + 'ta'), 2, 'keyed read, computed key');
check(readKey(keyed, keyNames[2]), undefined, 'keyed read, absent computed key');
writeKey(keyed, keyNames[2], 3);
check(keyed.gamma, 3, 'keyed store, computed key');
check(readKey(keyed, 'gamma'), 3, 'keyed read after the store');
check(readKey(keyed, keyNames[4]), Object.prototype, 'keyed __proto__');
check(readKey(keyed, keyNames[5]), Object.prototype.toString, 'keyed inherited');
var fromArray = Object.create([10, 20, 30]);
check(readKey(fromArray, keyNames[3]), 10, 'keyed index on an Array prototype');
check(readKey(fromArray, 'length'), 3, 'keyed length on an Array prototype');
var notAName = 'n' + Math.floor(1.5) + 'x' + 'yz';
writeKey(keyed, notAName, 'dynamic');
check(readKey(keyed, notAName), 'dynamic', 'keyed dynamic name');
check(Object.keys(keyed).join(), 'alpha,beta,gamma,n1xyz', 'keyed key order');
var typed = new Uint8Array(2);
writeKey(typed, '1', 7);
check(readKey(typed, '1'), 7, 'typed array string index');
check(readKey(typed, '-0'), undefined, 'typed array -0');
var wrapper = new String('ab');
check(readKey(wrapper, '1'), 'b', 'String object index');
var proxied2 = new Proxy({}, { get: function (t, k) { return 'p:' + k; } });
check(readKey(proxied2, 'alpha'), 'p:alpha', 'Proxy keyed read');
var setterObject = { set alpha(v) { log.push('alpha=' + v); } };
writeKey(setterObject, keyNames[0], 5);
check(log[log.length - 1], 'alpha=5', 'keyed store calls a setter');
var hop = Object.prototype.hasOwnProperty;
check(keyed.hasOwnProperty(keyNames[0]), true, 'hasOwnProperty');
check(keyed.hasOwnProperty('toString'), false, 'hasOwnProperty inherited');
check(keyed.hasOwnProperty(notAName), true, 'hasOwnProperty dynamic name');
check(hop.call(big, 'k41'), true, 'hasOwnProperty dictionary');
check(hop.call(big, 'k40'), true, 'hasOwnProperty dictionary accessor');
check(hop.call([1], '0'), true, 'hasOwnProperty array index');
check(hop.call([1], 'length'), true, 'hasOwnProperty array length');
check(hop.call('ab', '1'), true, 'hasOwnProperty string index');
check(hop.call(wrapper, 'length'), true, 'hasOwnProperty String object length');
check(hop.call(typed, '1'), true, 'hasOwnProperty typed array index');
check(hop.call({ 1: 'x' }, 1), true, 'hasOwnProperty number key');
var sym = Symbol('s'); var withSymbol = {}; withSymbol[sym] = 1;
check(hop.call(withSymbol, sym), true, 'hasOwnProperty symbol key');
var keyObject = { toString: function () { return 'alpha'; } };
check(hop.call(keyed, keyObject), true, 'hasOwnProperty object key');
var threw2 = false;
try { hop.call(null, 'x'); } catch (error) { threw2 = error instanceof TypeError; }
check(threw2, true, 'hasOwnProperty on null');

// Inherited reads on dictionary receivers (more than 64 keys).
function Wide() { for (var w = 0; w < 70; w++) this['w' + w] = w; }
Wide.prototype.method = function () { return 'Wide.method'; };
Object.defineProperty(Wide.prototype, 'getterName', { get: function () { return 'got:' + this.w1; } });
function callMethod(o) { return o.method(); }
function readGetter(o) { return o.getterName; }
function readAbsent(o) { return o.nowhere; }
var wide = new Wide(), wide2 = new Wide();
check(repeat(30, function () { return callMethod(wide); }), 'Wide.method', 'dictionary receiver, prototype method');
check(repeat(30, function () { return readGetter(wide); }), 'got:1', 'dictionary receiver, prototype getter');
check(repeat(30, function () { return readAbsent(wide); }), undefined, 'dictionary receiver, absent name');
check(callMethod(wide2), 'Wide.method', 'another dictionary receiver');
wide.method = function () { return 'own'; };
check(callMethod(wide), 'own', 'dictionary receiver gains the name');
check(callMethod(wide2), 'Wide.method', 'the other keeps the prototype method');
Wide.prototype.nowhere = 'somewhere';
check(readAbsent(wide2), 'somewhere', 'absent name added to the prototype');
Object.setPrototypeOf(wide2, { method: function () { return 'swapped'; } });
check(callMethod(wide2), 'swapped', 'dictionary receiver prototype replaced');
check(readAbsent(wide2), undefined, 'absent on the new prototype');
var wideNull = new Wide(); Object.setPrototypeOf(wideNull, null);
check(readAbsent(wideNull), undefined, 'dictionary receiver without a prototype');

// for-in over compact maps answers enumerability from the slot.
function forInKeys(o) { var r = []; for (var k in o) r.push(k); return r.join(); }
var enumerated = { a: 1, b: 2, c: 3 };
check(forInKeys(enumerated), 'a,b,c', 'for-in compact');
var enumChild = Object.create(enumerated); enumChild.d = 4; enumChild.a = 5;
check(forInKeys(enumChild), 'd,a,b,c', 'for-in shadowing');
var enumDeleted = { x: 1, y: 2 }, enumSeen = [];
for (var ek in enumDeleted) { enumSeen.push(ek); if (ek === 'x') delete enumDeleted.y; }
check(enumSeen.join(), 'x', 'for-in deletion during enumeration');
var enumHidden = Object.create({ hidden: 1 });
Object.defineProperty(enumHidden, 'hidden', { value: 2, enumerable: false });
check(forInKeys(enumHidden), '', 'non-enumerable own shadows enumerable inherited');
print('ok');
