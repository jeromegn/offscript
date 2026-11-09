// Loop reads of globals in a large function get the reader's hit inline
// (src/global_records.rs, `inline_read`): the hit is a current hit epoch's
// record. Every change of a name's record must still reach the loop: a
// redefinition as an accessor, a deletion, a re-creation, a write.
function eq(a, b, m) { if (!Object.is(a, b)) throw new Error(m + ': ' + a + ' !== ' + b); }
globalThis.g = 1; var k = 2;
globalThis.h = 3;
var getterCalls = 0;
Object.defineProperty(globalThis, 'acc', { get: function () { getterCalls++; return 4; }, configurable: true });

// Large enough (well above Wasmtime's inlining threshold) that the reads
// in its loops are inline sites; `filler` keeps it large without running.
function big(n, phase, filler) {
  var s = 0, t = 0, u = 0, w = 0;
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
  for (var i = 0; i < n; i++) {
    s += g;
    t += k;
    w += acc;
    if (phase === 1 && i === 9) Object.defineProperty(globalThis, 'g', { get: function () { return 100; }, configurable: true });
    if (phase === 2 && i === 9) delete globalThis.h;
    if (phase === 3 && i === 9) k = 20;
    u += h;
  }
  return [s, t, u, w];
}

for (var r = 0; r < 30; r++) eq(big(20, 0).join(), '20,40,60,80', 'plain ' + r);
eq(big(1, 0, { a: 1, b: 2, c: 3, d: 4, e: 5 }) > 0, true, 'filler runs');
eq(big(20, 3).join(), '20,220,60,80', 'write mid-loop');
k = 2;
getterCalls = 0;
eq(big(20, 1).join(), '1010,40,60,80', 'accessor mid-loop');
eq(getterCalls, 20, 'acc getter per read');
Object.defineProperty(globalThis, 'g', { value: 1, writable: true, configurable: true });
eq(big(20, 0).join(), '20,40,60,80', 'data again');
var threw = null;
try { big(20, 2); } catch (e) { threw = e; }
eq(threw instanceof ReferenceError, true, 'deleted global throws');
globalThis.h = 5;
eq(big(20, 0).join(), '20,40,100,80', 'recreated global');
print('global read inline loops ok');
