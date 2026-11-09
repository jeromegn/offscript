// Named stores in the loops of a large unit function take the compact own
// store inline (src/lookups.rs, `inline_store_at`). Dictionaries (marked by
// the store miss), setters, read-only and frozen properties, adds, and
// primitives must take the call.
"use strict";
function eq(a, b, m) { if (!Object.is(a, b)) throw new Error(m + ': ' + a + ' !== ' + b); }

function big(list, value, filler) {
  var s = 0;
  if (filler) {
    var x0 = filler.a + filler.b * 2 - filler.c / 3, x1 = x0 * x0 + filler.d, x2 = x1 - x0 + filler.e;
    var x3 = x2 * 3 + x1 * 2 + x0, x4 = x3 - x2 + x1 - x0, x5 = x4 * x3 - x2 * x1, x6 = x5 + x4 + x3 + x2;
    var x7 = x6 * 2 - x5 * 3 + x4, x8 = x7 + x6 - x5 * x4, x9 = x8 * x7 - x6 + x5, y0 = x9 + x8 * x7;
    var y1 = y0 - x9 + x8 * 2, y2 = y1 * y0 + x9, y3 = y2 - y1 * y0 + x9, y4 = y3 + y2 + y1 + y0;
    var y5 = y4 * y3 - y2 + y1, y6 = y5 + y4 * y3 - y2, y7 = y6 - y5 + y4 * 3, y8 = y7 * y6 + y5 - y4;
    var z0 = String(y8) + String(y7) + String(y6), z1 = z0.length + y5 + y4, z2 = [x0, x1, x2, x3, x4];
    var z3 = { a: x5, b: x6, c: x7, d: x8, e: x9 }, z4 = z2.map(function (v) { return v * z1; });
    var z5 = z4.reduce(function (p, v) { return p + v; }, 0) + z3.a + z3.b + z3.c + z3.d + z3.e;
    for (var q in z3) z5 += z3[q] * x0 - y0 + z1;
    if (z5 > 1e9) z5 = z5 / 2 + y1 - y2 * y3 + y4 - y5 * y6 + y7 - y8; else z5 = z5 * 3 - y8 + y7 - y6;
    filler.out = [z0, z1, z2, z3, z4, z5, x0 + x1 + x2 + x3 + x4 + x5 + x6 + x7 + x8 + x9];
    filler.more = { p: y0 + y1, q: y2 + y3, r: y4 + y5, s: y6 + y7, t: y8 + z1, u: z5 - z1 };
    return filler.out.length + filler.more.p + filler.more.q + filler.more.r + filler.more.s;
  }
  for (var i = 0; i < list.length; i++) {
    try { list[i].x = value + i; } catch (e) { s += e instanceof TypeError ? 1 : 1000; }
  }
  return s;
}

var plain = [];
for (var i = 0; i < 40; i++) plain.push({ x: 0, y: i });
for (var r = 0; r < 20; r++) { eq(big(plain, r), 0, 'plain ' + r); eq(plain[7].x, r + 7, 'stored ' + r); }
eq(big(null, 0, { a: 1, b: 2, c: 3, d: 4, e: 5 }) > 0, true, 'filler runs');

var dict = { x: 0 }; for (var k = 0; k < 64; k++) dict['k' + k] = k; delete dict.k0;
var setterValue = 0; var withSetter = { set x(v) { setterValue = v; } };
var readOnly = Object.defineProperty({}, 'x', { value: 5, writable: false });
var frozen = Object.freeze({ x: 6 });
var proto = { x: 1 }; var child = Object.create(proto);
var empty = {};
var mixed = [{ x: 0 }, dict, withSetter, readOnly, frozen, child, empty, { y: 1, x: 2 }];
for (var r = 0; r < 20; r++) {
  eq(big(mixed, 100), 2, 'mixed ' + r);
  eq(mixed[0].x, 100, 'plain in mixed'); eq(dict.x, 101, 'dictionary');
  eq(setterValue, 102, 'setter'); eq(readOnly.x, 5, 'read-only'); eq(frozen.x, 6, 'frozen');
  eq(child.x, 105, 'own add on child'); eq(proto.x, 1, 'prototype kept');
  eq(empty.x, 106, 'added'); eq(mixed[7].x, 107, 'other shape');
  delete child.x; delete empty.x;
}
eq(big(['str'], 0), 1, 'primitive store throws in strict code');
eq(big([undefined, { x: 0 }], 0), 1, 'undefined receiver');
print('named store inline loops ok');
