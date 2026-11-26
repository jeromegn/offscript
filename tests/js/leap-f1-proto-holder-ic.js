function assertEq(actual, expected, msg) {
  if (actual !== expected) {
    throw new Error((msg || 'assertEq') + ': expected ' + expected + ', got ' + actual);
  }
}

// 1. Depth-1 & depth-2 watched prototype-holder reads across polymorphic receiver shapes
var grand = { deep: 100 };
var parent = Object.create(grand);
parent.mid = 20;

function readChain(o) { return o.mid + o.deep; }

var polyReceivers = [
  Object.assign(Object.create(parent), { a: 1 }),
  Object.assign(Object.create(parent), { b: 2, c: 3 }),
  Object.assign(Object.create(parent), { d: 4, e: 5, f: 6 }),
  Object.assign(Object.create(parent), { g: 7 }),
];
for (var r = 0; r < 200; r++) {
  assertEq(readChain(polyReceivers[r & 3]), 120, 'chain-warm');
}

// Shadowing on one receiver AFTER warmup (Bloom filter must reject own key!)
polyReceivers[1].mid = 200;
polyReceivers[2].deep = 1000;
for (var r = 0; r < 100; r++) {
  assertEq(readChain(polyReceivers[0]), 120, 'shadow-r0');
  assertEq(readChain(polyReceivers[1]), 300, 'shadow-r1');
  assertEq(readChain(polyReceivers[2]), 1020, 'shadow-r2');
  assertEq(readChain(polyReceivers[3]), 120, 'shadow-r3');
}

// Shadowing depth-2 property on intermediate depth-1 prototype AFTER warmup
parent.deep = 500;
assertEq(readChain(polyReceivers[0]), 520, 'mid-shadow-r0');
assertEq(readChain(polyReceivers[1]), 700, 'mid-shadow-r1');
assertEq(readChain(polyReceivers[2]), 1020, 'mid-shadow-r2');

// Deleting intermediate shadow restores depth-2 value
delete parent.deep;
assertEq(readChain(polyReceivers[0]), 120, 'mid-unshadow-r0');

// Reconfiguring prototype data property to getter AFTER warmup
var protoGetterCalls = 0;
Object.defineProperty(grand, 'deep', {
  get: function () { protoGetterCalls++; return (this.a || this.g || 0) + 40; },
  configurable: true,
});
assertEq(readChain(polyReceivers[0]), 20 + 41, 'proto-getter-r0');
assertEq(readChain(polyReceivers[3]), 20 + 47, 'proto-getter-r3');
assertEq(protoGetterCalls, 2, 'proto-getter-calls');

// 2. Mode -17 depth-1 prototype PIC (2, 3, 4, 5 distinct prototypes + own shadow)
function callM(o, d) { return o.m(d); }
function readP(o) { return o.p; }

function C0(x) { this.x = x; }
C0.prototype.p = 10;
C0.prototype.m = function (d) { return this.x + d + 1; };

function C1(x) { this.a = 0; this.x = x; }
C1.prototype.p = 20;
C1.prototype.m = function (d) { return this.x + d + 2; };

function C2(x) { this.b = 0; this.x = x; }
C2.prototype.p = 30;
C2.prototype.m = function (d) { return this.x + d + 3; };

function C3(x) { this.c = 0; this.x = x; }
C3.prototype.p = 40;
C3.prototype.m = function (d) { return this.x + d + 4; };

function C4(x) { this.d = 0; this.x = x; }
C4.prototype.p = 50;
C4.prototype.m = function (d) { return this.x + d + 5; };

var insts = [new C0(1), new C1(2), new C2(3), new C3(4), new C4(5)];
// First warm with 3 prototypes (fills mode -17 slots 4, 12, 16)
for (var r = 0; r < 150; r++) {
  var k = r % 3;
  assertEq(readP(insts[k]), (k + 1) * 10, 'pic3-p-' + k);
  assertEq(callM(insts[k], 10), (k + 1) + 10 + (k + 1), 'pic3-m-' + k);
}
// Now add 4th and 5th prototypes (overflows mode -17 -> chain cache fallback)
for (var r = 0; r < 150; r++) {
  var k = r % 5;
  assertEq(readP(insts[k]), (k + 1) * 10, 'pic5-p-' + k);
  assertEq(callM(insts[k], 10), (k + 1) + 10 + (k + 1), 'pic5-m-' + k);
}
// Mutate a prototype property in-place & shadow on an instance
C1.prototype.p = 222;
insts[2].p = 333;
insts[0].m = function (d) { return 999 + d; };
assertEq(readP(insts[0]), 10, 'mut-p0');
assertEq(readP(insts[1]), 222, 'mut-p1');
assertEq(readP(insts[2]), 333, 'mut-p2');
assertEq(callM(insts[0], 1), 1000, 'shadow-m0');
assertEq(callM(insts[1], 1), 2 + 1 + 2, 'mut-m1');

// 3. Object.setPrototypeOf invalidation after warmup
var altProto = { p: 777, m: function (d) { return 700 + d; } };
Object.setPrototypeOf(insts[0], altProto);
assertEq(readP(insts[0]), 777, 'setproto-p');
delete insts[0].m;
assertEq(callM(insts[0], 5), 705, 'setproto-m');

// 4. Dictionary prototype (>64 properties) at method & read sites
var bigProto = { k: 42, fn: function (x) { return x * 2; } };
for (var i = 0; i < 70; i++) bigProto['bp' + i] = i;
var bigChild = Object.create(bigProto);
bigChild.own = 1;
function readBig(o) { return o.k + o.fn(5); }
for (var r = 0; r < 100; r++) {
  assertEq(readBig(bigChild), 52, 'dict-proto');
}
bigProto.k = 43;
assertEq(readBig(bigChild), 53, 'dict-proto-mut');
delete bigProto.k;
assertEq(bigChild.k, undefined, 'dict-proto-del');

// 5. Watched absent-chain reads & invalidation
var absProto = { present: 1 };
function readAbsent(o) { return o.nope; }
var absObjs = [
  Object.assign(Object.create(absProto), { x: 1 }),
  Object.assign(Object.create(absProto), { y: 2, z: 3 }),
];
for (var r = 0; r < 150; r++) {
  assertEq(readAbsent(absObjs[r & 1]), undefined, 'absent-warm');
}
absProto.nope = 'appeared';
assertEq(readAbsent(absObjs[0]), 'appeared', 'absent-invalidated-proto');
assertEq(readAbsent(absObjs[1]), 'appeared', 'absent-invalidated-proto-2');
delete absProto.nope;
assertEq(readAbsent(absObjs[0]), undefined, 'absent-restored');
absObjs[1].nope = 'own-appeared';
assertEq(readAbsent(absObjs[0]), undefined, 'absent-own-0');
assertEq(readAbsent(absObjs[1]), 'own-appeared', 'absent-own-1');

// 6. Distinct prototypes sharing identical compact shape & cross-realm shapes
var pSame1 = { tag: 'P1', fn: function () { return this.id + 100; } };
var pSame2 = { tag: 'P2', fn: function () { return this.id + 200; } };
var cSame1 = Object.assign(Object.create(pSame1), { id: 1 });
var cSame2 = Object.assign(Object.create(pSame2), { id: 2 });
function readSameTag(o) { return o.tag; }
function callSameFn(o) { return o.fn(); }
for (var r = 0; r < 150; r++) {
  assertEq(readSameTag(cSame1), 'P1', 'same-shape-proto-1');
  assertEq(readSameTag(cSame2), 'P2', 'same-shape-proto-2');
  assertEq(callSameFn(cSame1), 101, 'same-shape-fn-1');
  assertEq(callSameFn(cSame2), 202, 'same-shape-fn-2');
}

if (typeof $262 === 'object' && typeof $262.createRealm === 'function') {
  var other = $262.createRealm().global;
  var rProto = other.Object.create(other.Object.prototype);
  rProto.tag = 'OTHER';
  var rObj = other.Object.create(rProto);
  rObj.id = 9;
  assertEq(readSameTag(rObj), 'OTHER', 'cross-realm-read');
  other.Object.defineProperty(other.Object.prototype, 'realmOnly', {
    set: function (v) { this._r = v * 3; },
    configurable: true,
  });
  function writeRealm(o, v) { o.realmOnly = v; }
  for (var i = 0; i < 100; i++) {
    var localObj = {};
    writeRealm(localObj, i);
    assertEq(localObj.realmOnly, i, 'local-realm-add');
  }
  var foreignObj = new other.Object();
  writeRealm(foreignObj, 7);
  assertEq(foreignObj._r, 21, 'foreign-realm-setter');
}
