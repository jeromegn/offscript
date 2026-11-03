// Map and Set methods are protocol-free built-ins (src/call_protocol.rs), and
// read sites serve methods of Maps, Sets and other objects whose named
// properties are ordinary (fs_read_named_property_miss) from their cells.
// Everything a complete lookup and the protocol provide must still hold.
function check(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + String(actual) + ' !== ' + String(expected));
}
function throwsType(f, label) {
  try { f(); } catch (e) { check(e instanceof TypeError, true, label); return; }
  throw new Error(label + ': no TypeError');
}

var m = new Map([['a', 1], ['b', 2]]);
var s = new Set([1, 2, 3]);
var total = 0;
for (var i = 0; i < 50; i++) {
  total += m.get(i & 1 ? 'a' : 'b') + (s.has(i & 3) ? 1 : 0);
  m.set('c' + (i & 3), i);
}
check(total, 50 * 1.5 + 37, 'map and set calls in a loop');
check(m.size, 6, 'size getter');
check(s.size, 3, 'set size getter');

// One site, receivers of several kinds: the cell must not confuse them.
function getter(x) { return x.get('a'); }
var plain = { get: function (k) { return 'plain ' + k; } };
var weak = new WeakMap(); var key = {}; weak.set(key, 7);
for (var j = 0; j < 10; j++) {
  check(getter(m), 1, 'map at a shared site');
  check(getter(plain), 'plain a', 'plain object at a shared site');
}
function weakGetter(x) { return x.get(key); }
for (j = 0; j < 10; j++) check(weakGetter(weak), 7, 'weak map at a site');

// Own properties shadow the prototype's method after the site recorded it.
function hasA(x) { return x.has('a'); }
for (j = 0; j < 5; j++) check(hasA(m), true, 'has before shadowing');
m.has = function () { return 'own'; };
check(hasA(m), 'own', 'own property shadows the prototype method');
delete m.has;
check(hasA(m), true, 'deleting the own property restores the method');

// Monkey-patched and deleted prototype methods.
var original = Map.prototype.get;
Map.prototype.get = function (k) { return 'patched ' + k; };
check(getter(m), 'patched a', 'patched prototype method');
Map.prototype.get = original;
check(getter(m), 1, 'restored prototype method');
var savedHas = Set.prototype.has;
delete Set.prototype.has;
throwsType(function () { s.has(1); }, 'deleted method is not callable');
Set.prototype.has = savedHas;
check(s.has(1), true, 'reinstalled method');

// Subclasses, and a prototype swapped under the site.
class Counting extends Map {
  get(k) { return (super.get(k) || 0) + 100; }
}
var c = new Counting([['a', 1]]);
for (j = 0; j < 5; j++) check(getter(c), 101, 'subclass override');
Object.setPrototypeOf(c, Map.prototype);
check(getter(c), 1, 'prototype changed back to Map.prototype');
Object.setPrototypeOf(c, { get: function () { return 'other'; } });
check(getter(c), 'other', 'prototype without Map methods');

// Proxies of Maps take the complete lookup (and fail on the receiver).
var proxied = new Proxy(m, {});
throwsType(function () { getter(proxied); }, 'Map method on a Proxy receiver');
var traps = 0;
var tracing = new Proxy(new Map([['a', 5]]), { get: function (t, k) { traps++; var v = t[k]; return typeof v === 'function' ? v.bind(t) : v; } });
check(getter(tracing), 5, 'proxy get trap supplies the method');
check(traps, 1, 'proxy trap ran once');

// Wrong receivers, construction and strictness of the caller.
throwsType(function () { Map.prototype.get.call(s, 1); }, 'set receiver for a map method');
throwsType(function () { Set.prototype.add.call({}, 1); }, 'plain receiver for a set method');
throwsType(function () { new m.get('a'); }, 'map methods are not constructors');
(function () {
  'use strict';
  check(m.get('a'), 1, 'strict caller');
  throwsType(function () { Map.prototype.set.call(null, 1, 2); }, 'strict caller, null receiver');
  var sizeGetter = Object.getOwnPropertyDescriptor(Map.prototype, 'size').get;
  check(sizeGetter.call(m), 6, 'size getter from strict code');
})();
check(Object.getOwnPropertyDescriptor(Set.prototype, 'size').get.name, 'get size', 'getter name');

// Other objects whose named properties are ordinary.
var d = new Date(0);
function time(x) { return x.getTime(); }
for (j = 0; j < 5; j++) check(time(d), 0, 'date method at a site');
d.getTime = function () { return 'own time'; };
check(time(d), 'own time', 'own method on a date');
var re = /a+/g;
function test(x) { return x.test('aaa'); }
for (j = 0; j < 3; j++) check(test(re), j % 2 === 0, 'regexp method at a site');
var boxed = Object(true);
function value(x) { return x.valueOf(); }
for (j = 0; j < 3; j++) check(value(boxed), true, 'boxed boolean method');
var err = new TypeError('x');
function text(x) { return x.toString(); }
for (j = 0; j < 3; j++) check(text(err), 'TypeError: x', 'error method');
var bytes = new Uint8Array([1, 2, 3]);
function sub(x) { return x.subarray(1).length; }
for (j = 0; j < 3; j++) check(sub(bytes), 2, 'typed array method');
print('ok');
