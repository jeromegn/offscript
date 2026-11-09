// Named reads in the loops of a large unit function take the own hit
// inline (src/lookups.rs, `inline_loop_reads`): a compact own data property
// whose shape the site recorded. Every other receiver must take the call:
// other shapes, dictionaries, accessors, inherited properties, primitives,
// proxies, and null (a TypeError).
function eq(a, b, m) { if (!Object.is(a, b)) throw new Error(m + ': ' + a + ' !== ' + b); }

function big(list, filler) {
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
    var v = list[i].x;
    s += typeof v === 'number' ? v : (v === undefined ? 1000 : 100);
  }
  return s;
}

function Point(x) { this.x = x; }
var plain = [];
for (var i = 0; i < 40; i++) plain.push({ x: i % 3 });
for (var r = 0; r < 20; r++) eq(big(plain), 39, 'plain ' + r);
eq(big(null, { a: 1, b: 2, c: 3, d: 4, e: 5 }) > 0, true, 'filler runs');

// A recorded shape whose slot changes value: the inline read sees writes.
plain[5].x = 50; eq(big(plain), 39 - 2 + 50, 'write seen');
plain[5].x = 2;

// Mixed receivers at the same site.
var dict = { x: 7 }; for (var k = 0; k < 64; k++) dict['k' + k] = k; delete dict.k0;
var acc = {}; var gets = 0;
Object.defineProperty(acc, 'x', { get: function () { gets++; return 9; }, enumerable: true });
var proto = { x: 11 }; var child = Object.create(proto);
var other = { y: 1, x: 13 };
var mixed = [{ x: 1 }, dict, acc, child, other, new Point(3), 'str', 5, { x: 'text' }, {}, [1, 2]];
var want = 1 + 7 + 9 + 11 + 13 + 3 + 1000 + 1000 + 100 + 1000 + 1000;
for (var r = 0; r < 20; r++) eq(big(mixed), want, 'mixed ' + r);
eq(gets, 20, 'getter per read');

// An own data property turning into an accessor on a recorded shape.
var turn = [{ x: 4 }, { x: 4 }];
for (var r = 0; r < 20; r++) eq(big(turn), 8, 'turn ' + r);
Object.defineProperty(turn[1], 'x', { get: function () { return 6; } });
eq(big(turn), 10, 'accessor after record');
delete turn[0].x; eq(big(turn), 1006, 'deleted own');
proto.x = 12; eq(big([child]), 12, 'inherited write');

if (typeof Proxy === 'function') {
  var p = new Proxy({}, { get: function (t, key) { return key === 'x' ? 21 : undefined; } });
  eq(big([{ x: 1 }, p]), 22, 'proxy');
}
var threw = null;
try { big([{ x: 1 }, null]); } catch (e) { threw = e; }
eq(threw instanceof TypeError, true, 'null receiver throws');
print('named read inline loops ok');
