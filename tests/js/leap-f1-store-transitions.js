function assertEq(actual, expected, msg) {
  if (actual !== expected) {
    throw new Error((msg || 'assertEq') + ': expected ' + expected + ', got ' + actual);
  }
}

// 1. Alternating constructors sharing the empty shape (per-site transition hint index)
function Fiber(a, b, c, d, e, f, g) {
  this.a = a;
  this.b = b;
  this.c = c;
  this.d = d;
  this.e = e;
  this.f = f;
  this.g = g;
}
function Alt(id, name, val, next) {
  this.id = id;
  this.name = name;
  this.val = val;
  this.next = next;
}
function Third(z, y) {
  this.z = z;
  this.y = y;
}
for (var i = 0; i < 300; i++) {
  var f = new Fiber(i, i + 1, i + 2, i + 3, i + 4, i + 5, i + 6);
  var a = new Alt(i, 'n' + i, i * 2, f);
  var t = new Third(i + 9, i + 10);
  assertEq(f.a + f.g, i + i + 6, 'fiber');
  assertEq(a.id + a.val, i * 3, 'alt');
  assertEq(t.z + t.y, 2 * i + 19, 'third');
}

// 2. Values array growth past 4, 6, 12, 24, 48, and 64 -> dictionary
function buildMany(n) {
  var o = {};
  for (var i = 0; i < n; i++) o['k' + i] = i;
  return o;
}
var o70 = buildMany(70);
for (var i = 0; i < 70; i++) assertEq(o70['k' + i], i, 'grow-' + i);

// 3. Polymorphic additions across shapes AND Object.create(null)
function stamp(o, v) {
  o.stamped = v;
  o.ver = 2;
}
for (var i = 0; i < 200; i++) {
  var k = i & 3;
  var o = k === 0 ? { x: i }
    : k === 1 ? { y: i, z: 1 }
    : k === 2 ? { p: i, q: 2, r: 3 }
    : Object.create(null);
  stamp(o, i + 10);
  assertEq(o.stamped, i + 10, 'poly-add-stamped');
  assertEq(o.ver, 2, 'poly-add-ver');
}

// 4. Prototype setter installed AFTER warmup of property-addition store site
var setterBase = {};
function addTracked(o, v) { o.tracked = v; }
for (var i = 0; i < 150; i++) {
  var o = Object.create(setterBase);
  addTracked(o, i);
  assertEq(o.tracked, i, 'pre-setter');
  assertEq(Object.prototype.hasOwnProperty.call(o, 'tracked'), true, 'pre-setter-own');
}
var setterLog = [];
Object.defineProperty(setterBase, 'tracked', {
  set: function (v) { setterLog.push(v); this._backing = v * 10; },
  get: function () { return this._backing; },
  configurable: true,
});
for (var i = 0; i < 10; i++) {
  var o = Object.create(setterBase);
  addTracked(o, i + 1);
  assertEq(Object.prototype.hasOwnProperty.call(o, 'tracked'), false, 'post-setter-not-own');
  assertEq(o._backing, (i + 1) * 10, 'post-setter-ran');
}
assertEq(setterLog.length, 10, 'setter-log-len');

// 5. Read-only inherited property installed AFTER warmup
var roBase = {};
function addRo(o, v) {
  'use strict';
  o.ro = v;
}
for (var i = 0; i < 150; i++) {
  var o = Object.create(roBase);
  addRo(o, i);
  assertEq(o.ro, i, 'pre-ro');
}
Object.defineProperty(roBase, 'ro', { value: 99, writable: false, configurable: true });
var roThrew = false;
var roChild = Object.create(roBase);
try {
  addRo(roChild, 123);
} catch (e) {
  roThrew = e instanceof TypeError;
}
assertEq(roThrew, true, 'strict-ro-throws');
assertEq(roChild.ro, 99, 'ro-unchanged');
assertEq(Object.prototype.hasOwnProperty.call(roChild, 'ro'), false, 'ro-not-own');

// 6. Non-extensible, sealed, and frozen objects at a warm addition store site
function addExtStrict(o, v) {
  'use strict';
  o.fresh = v;
}
function addExtSloppy(o, v) {
  o.fresh = v;
}
for (var i = 0; i < 150; i++) {
  var a = {}; addExtStrict(a, i); assertEq(a.fresh, i, 'ext-strict-warm');
  var b = {}; addExtSloppy(b, i); assertEq(b.fresh, i, 'ext-sloppy-warm');
}
var nonExt = Object.preventExtensions({});
var sealed = Object.seal({});
var frozen = Object.freeze({});
var strictErrors = 0;
for (var obj of [nonExt, sealed, frozen]) {
  addExtSloppy(obj, 42);
  assertEq(obj.fresh, undefined, 'sloppy-nonext-ignored');
  try { addExtStrict(obj, 42); } catch (e) { if (e instanceof TypeError) strictErrors++; }
}
assertEq(strictErrors, 3, 'strict-nonext-throws');

// 7. Mutating a WATCHED prototype via a warm add store site must bump watch epoch!
function addProtoField(p, v) { p.sharedField = v; }
function readProtoField(c) { return c.sharedField; }
// Warm addProtoField on ordinary objects
for (var i = 0; i < 150; i++) {
  var tmp = {};
  addProtoField(tmp, i);
}
var watchedProto = { base: 1 };
var watchedChild = Object.create(watchedProto);
// Warm watched absent read so watchedProto gets FS_MAP_WATCHED
for (var i = 0; i < 150; i++) {
  assertEq(readProtoField(watchedChild), undefined, 'watched-before-add');
}
// Now add sharedField to watchedProto via the warm add store site!
addProtoField(watchedProto, 555);
assertEq(readProtoField(watchedChild), 555, 'watched-after-add');

// 8. Mixed update + add at the same store site (and non-writable own property)
function writeMixed(o, v) { o.x = v; }
var u0 = { x: 1 };
var u1 = { a: 0, x: 2 };
var u2 = { a: 0, b: 1, x: 3 };
for (var i = 0; i < 150; i++) {
  writeMixed(u0, i);
  writeMixed(u1, i + 1);
  writeMixed(u2, i + 2);
  var fresh = { k: i };
  writeMixed(fresh, i + 3);
  assertEq(fresh.x, i + 3, 'mixed-add');
}
assertEq(u0.x, 149, 'mixed-u0');
assertEq(u1.x, 150, 'mixed-u1');
assertEq(u2.x, 151, 'mixed-u2');
Object.defineProperty(u1, 'x', { value: 77, writable: false, configurable: true });
writeMixed(u1, 999);
assertEq(u1.x, 77, 'mixed-nonwritable');

// 9. An inherited setter two levels up, after reads recorded its holder for
// the same receiver shape and prototype: stores must keep calling it.
var setLog = [];
var setGrand = {};
Object.defineProperty(setGrand, 'x', {
  get: function () { return 7; },
  set: function (v) { setLog.push(v); },
  configurable: true,
  enumerable: true,
});
var setParent = Object.create(setGrand);
setParent.p = 1;
function makeSetChild() { var o = Object.create(setParent); o.a = 1; return o; }
function readSetX(o) { return o.x; }
function writeSetX(o, v) { o.x = v; }
for (var i = 0; i < 60; i++) assertEq(readSetX(makeSetChild()), 7, 'setter-read');
for (var i = 0; i < 60; i++) {
  var sc = makeSetChild();
  writeSetX(sc, i);
  assertEq(Object.prototype.hasOwnProperty.call(sc, 'x'), false, 'setter-not-own');
}
assertEq(setLog.length, 60, 'setter-calls');
class SetBase { set y(v) { this._y = v * 2; } get y() { return this._y; } }
class SetMid extends SetBase {}
function makeSetMid() { var c = new SetMid(); c.b = 1; return c; }
function readSetY(c) { return c.y; }
function writeSetY(c, v) { c.y = v; }
for (var i = 0; i < 60; i++) readSetY(makeSetMid());
for (var i = 0; i < 60; i++) {
  var sm = makeSetMid();
  writeSetY(sm, i);
  assertEq(sm._y, i * 2, 'class-setter');
  assertEq(Object.prototype.hasOwnProperty.call(sm, 'y'), false, 'class-setter-not-own');
}

// 10. Null-prototype receivers of different layouts at one warm add site,
// including one that already owns the name.
function addTag(o, v) { o.tag = v; }
for (var i = 0; i < 120; i++) {
  var np = Object.create(null);
  if (i & 1) np.first = i;
  if (i & 2) np.tag = -1;
  addTag(np, i);
  assertEq(np.tag, i, 'null-proto-tag');
  assertEq(Object.keys(np).length, 1 + (i & 1), 'null-proto-keys');
}
var frozenNull = Object.freeze(Object.create(null));
addTag(frozenNull, 5);
assertEq(frozenNull.tag, undefined, 'frozen-null-proto');
