function assertEq(actual, expected, msg) {
  if (actual !== expected) {
    throw new Error((msg || 'assertEq') + ': expected ' + expected + ', got ' + actual);
  }
}

// 1. 2-shape, 3-shape, 4-shape polymorphic own reads (plain & arithmetic split)
function read2(o) { return o.x + o.y; }
function read4(o) { return o.x + o.y; }
function readVal(o) { return o.tag; }

var s2 = [
  { x: 1, y: 2, tag: 'a' },
  { pad: 0, y: 20, x: 10, tag: 'b' },
];
var s4 = [
  { x: 1, y: 2, tag: 's0' },
  { a: 0, y: 4, x: 3, tag: 's1' },
  { a: 0, b: 1, x: 5, y: 6, tag: 's2' },
  { a: 0, b: 1, c: 2, y: 8, x: 7, tag: 's3' },
];
for (var r = 0; r < 200; r++) {
  assertEq(read2(s2[r & 1]), (r & 1) ? 30 : 3, 'poly2');
  var idx = r & 3;
  assertEq(read4(s4[idx]), (idx * 2 + 1) + (idx * 2 + 2), 'poly4');
  assertEq(readVal(s4[idx]), 's' + idx, 'poly4-val');
}

// 2. Megamorphic (>4 shapes, same-slot & different-slot, wide shapes up to 40 keys)
function readMega(o) { return o.target; }
function readMegaSplit(o) { return o.target + 1; }
var mega = [];
for (var i = 0; i < 12; i++) {
  var o = {};
  for (var j = 0; j < i * 3; j++) o['p' + j] = j;
  o.target = i * 10;
  o['tail' + i] = i;
  mega.push(o);
}
for (var r = 0; r < 100; r++) {
  for (var i = 0; i < mega.length; i++) {
    assertEq(readMega(mega[i]), i * 10, 'mega-' + i);
    assertEq(readMegaSplit(mega[i]), i * 10 + 1, 'mega-split-' + i);
  }
}

// 3. Same-slot shared-hint megamorphic shapes
function readShared(o) { return o.k; }
var shared = [];
for (var i = 0; i < 10; i++) {
  var o = { k: i + 100 };
  o['u' + i] = i;
  shared.push(o);
}
for (var r = 0; r < 100; r++) {
  for (var i = 0; i < shared.length; i++) {
    assertEq(readShared(shared[i]), i + 100, 'shared-' + i);
  }
}

// 4. Own accessor mixed into a warm polymorphic PIC
function readMix(o) { return o.v; }
var m0 = { v: 1 };
var m1 = { a: 0, v: 2 };
var m2 = { a: 0, b: 1, v: 3 };
for (var r = 0; r < 100; r++) {
  assertEq(readMix(m0), 1, 'mix0');
  assertEq(readMix(m1), 2, 'mix1');
  assertEq(readMix(m2), 3, 'mix2');
}
var getterHits = 0;
var mGetter = { a: 0, b: 1, c: 2, bias: 50 };
Object.defineProperty(mGetter, 'v', {
  get: function () { getterHits++; return this.bias + 7; },
  configurable: true,
});
assertEq(readMix(mGetter), 57, 'mix-getter');
assertEq(getterHits, 1, 'getter-hits-1');
// Reconfigure m1 in-place from data to getter after warming the PIC
Object.defineProperty(m1, 'v', {
  get: function () { getterHits++; return this.a + 99; },
  configurable: true,
});
for (var r = 0; r < 50; r++) {
  assertEq(readMix(m0), 1, 'post-reconfig-m0');
  assertEq(readMix(m1), 99, 'post-reconfig-m1');
  assertEq(readMix(m2), 3, 'post-reconfig-m2');
}
assertEq(getterHits, 51, 'getter-hits-51');

// 5. Dictionary promotion (>64 keys) and Object.create(null) at warm polymorphic sites
var dictObj = { v: 777 };
for (var i = 0; i < 70; i++) dictObj['d' + i] = i;
var nullProto = Object.create(null);
nullProto.v = 888;
for (var r = 0; r < 50; r++) {
  assertEq(readMix(dictObj), 777, 'dict-at-pic');
  assertEq(readMix(nullProto), 888, 'null-proto-at-pic');
  assertEq(readMix(m0), 1, 'm0-after-dict');
}

// 6. Megamorphic site receiving own getter and inherited prototype property
var megaProto = { target: 4242 };
var megaInherited = Object.create(megaProto);
megaInherited.p0 = 1;
megaInherited.extraM = 2;
var megaGetterObj = { p0: 1, p1: 2, p2: 3, bias: 100 };
Object.defineProperty(megaGetterObj, 'target', {
  get: function () { return this.bias + 5; },
  configurable: true,
});
for (var r = 0; r < 50; r++) {
  assertEq(readMega(megaInherited), 4242, 'mega-inherited');
  assertEq(readMegaSplit(megaInherited), 4243, 'mega-split-inherited');
  assertEq(readMega(megaGetterObj), 105, 'mega-getter');
  assertEq(readMegaSplit(megaGetterObj), 106, 'mega-split-getter');
  assertEq(readMega(mega[r % mega.length]), (r % mega.length) * 10, 'mega-still-ok');
}
