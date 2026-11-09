// Every instance starts at the one empty shape, whose recent transition
// alternates when constructors do. The runtime's add path then takes the
// next shape from the shape hint table (src/lookups.rs, `add`) instead of
// the miss; it must still respect setters, read-only inherited names,
// non-extensible receivers and non-default attributes.
"use strict";
function eq(a, b, m) { if (!Object.is(a, b)) throw new Error(m + ': ' + a + ' !== ' + b); }
function A(v) { this.a = v; this.b = v + 1; }
function B(v) { this.c = v; this.d = v + 2; }
function C(v) { this.a = v; this.e = v + 3; }
for (var r = 0; r < 200; r++) {
  var x = new A(r), y = new B(r), z = new C(r);
  eq(Object.keys(x).join(), 'a,b', 'A keys ' + r); eq(x.a + x.b, 2 * r + 1, 'A values ' + r);
  eq(Object.keys(y).join(), 'c,d', 'B keys ' + r); eq(y.c + y.d, 2 * r + 2, 'B values ' + r);
  eq(Object.keys(z).join(), 'a,e', 'C keys ' + r); eq(z.e, r + 3, 'C values ' + r);
}
// A setter installed on one prototype after the sites recorded their adds.
var seen = [];
Object.defineProperty(B.prototype, 'c', { set: function (v) { seen.push(v); }, configurable: true });
for (var r = 0; r < 20; r++) {
  var x = new A(r), y = new B(r);
  eq(Object.keys(x).join(), 'a,b', 'A after setter ' + r);
  eq(Object.keys(y).join(), 'd', 'B setter intercepts ' + r);
}
eq(seen.length, 20, 'setter calls');
delete B.prototype.c;
// A read-only inherited name.
Object.defineProperty(A.prototype, 'a', { value: 'ro', writable: false, configurable: true });
for (var r = 0; r < 5; r++) {
  var threw = false;
  try { new A(r); } catch (e) { threw = e instanceof TypeError; }
  eq(threw, true, 'read-only inherited ' + r);
  eq(Object.keys(new C(r)).join(), 'a,e', 'C unaffected ' + r);
}
delete A.prototype.a;
// Same parent and key, other attributes: the table holds both shapes.
for (var r = 0; r < 20; r++) {
  var o = {}; Object.defineProperty(o, 'a', { value: r, enumerable: false, writable: true, configurable: true });
  var x = new A(r);
  eq(Object.keys(o).length, 0, 'non-enumerable ' + r);
  eq(Object.getOwnPropertyDescriptor(x, 'a').enumerable, true, 'A enumerable ' + r);
  eq(new B(r).d, r + 2, 'B ' + r);
}
// A non-extensible receiver.
function D(o) { o.a = 1; }
for (var r = 0; r < 20; r++) {
  new B(r);
  var sealed = Object.preventExtensions({});
  var threw = false;
  try { D(sealed); } catch (e) { threw = e instanceof TypeError; }
  eq(threw, true, 'non-extensible ' + r); eq(Object.keys(sealed).length, 0, 'no add ' + r);
  var open = {}; D(open); eq(open.a, 1, 'extensible ' + r);
}
print('ok');
