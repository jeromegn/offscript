function assert(cond, msg) {
  if (!cond) throw new Error("FAIL: " + msg);
}

// 1. Numeric leaf arithmetic (split and boxed consumers), -0, NaN, Infinity.
function add2(a, b) { return a + b; }
function mix(a, b, c) { return (a - b) * c / 2 + (-a); }
function clamp(x, lo, hi) {
  if (x < lo) return lo;
  if (x > hi) return hi;
  return x;
}

var sum = 0;
for (var i = 0; i < 500; i++) sum += add2(i, 1);
assert(sum === 125250, "add2 split sum: " + sum);

var boxed = [];
for (var i = 0; i < 10; i++) boxed.push(add2(i, 2));
assert(boxed.join(",") === "2,3,4,5,6,7,8,9,10,11", "add2 boxed");

assert(Object.is(add2(-0, -0), -0), "add2 -0");
assert(Object.is(add2(-0, 0), 0), "add2 -0 + 0");
assert(Number.isNaN(add2(NaN, 1)), "add2 NaN");
assert(mix(10, 4, 3) === -1, "mix exact: " + mix(10, 4, 3));
assert(add2("foo", "bar") === "foobar", "add2 string fallback");

var csum = 0;
for (var i = 0; i < 100; i++) csum += clamp(i & 31, 5, 25);
assert(csum === 1490, "clamp sum: " + csum);

// 2. Non-number valueOf throw preserves callee name in Error.stack.
var errStack = "";
var bad = { valueOf: function badValueOf() { throw new Error("coerce-boom"); } };
for (var i = 0; i < 5; i++) {
  try {
    add2(i === 4 ? bad : i, 1);
  } catch (e) {
    errStack = String(e.stack);
  }
}
assert(errStack.indexOf("add2") !== -1, "add2 in Error.stack on valueOf throw: " + errStack);

// 3. Property-reading leaves and dynamic fallbacks (getter, Proxy, proto, null throw).
function getX(o) { return o.x; }
var objs = [];
for (var i = 0; i < 32; i++) objs.push({ x: i, y: i + 1 });
var psum = 0;
for (var i = 0; i < 200; i++) psum += getX(objs[i & 31]);
assert(psum === 3004, "getX mono sum: " + psum);

var getterHits = 0;
var withGetter = { get x() { getterHits++; return 77; } };
assert(getX(withGetter) === 77 && getterHits === 1, "getX getter fallback");

var proxyHits = 0;
var withProxy = new Proxy({ x: 88 }, { get(t, k) { proxyHits++; return t[k] + 1; } });
assert(getX(withProxy) === 89 && proxyHits === 1, "getX proxy fallback");

var protoObj = Object.create({ x: 99 });
assert(getX(protoObj) === 99, "getX prototype fallback");

var propStack = "";
try {
  getX(null);
} catch (e) {
  propStack = String(e.stack);
}
assert(propStack.indexOf("getX") !== -1, "getX in Error.stack on null: " + propStack);

// 4. Method leaf with `this.bias + a + b`.
var methObj = { bias: 3, add(a, b) { return a + b + this.bias; } };
var msum = 0;
for (var i = 0; i < 300; i++) msum += methObj.add(i, 1);
assert(msum === 46050, "methObj.add sum: " + msum);

// 5. Distinct closures sharing one code entry read their own captured scopes.
function makeAdder(k) {
  return function adder(x) { return x + k; };
}
var add10 = makeAdder(10);
var add20 = makeAdder(20);
var aSum = 0;
for (var i = 0; i < 100; i++) {
  var f = (i & 1) === 0 ? add10 : add20;
  aSum += f(i);
}
assert(aSum === 6450, "distinct closure scopes: " + aSum);

// 6. Rebound binding mid-loop triggers guard fallback.
function rebindable(x) { return x + 1; }
var rSum = 0;
for (var i = 0; i < 20; i++) {
  if (i === 10) rebindable = function (x) { return x * 10; };
  rSum += rebindable(i);
}
assert(rSum === 55 + 1450, "rebound callee: " + rSum);

// 7. Sloppy & strict receiver semantics.
function sloppyRec() { return this === globalThis ? 1 : (typeof this === "object" ? 2 : 3); }
function strictRec() { "use strict"; return this === undefined ? 10 : (this === 7 ? 20 : 30); }
var recSum = 0;
for (var i = 0; i < 20; i++) {
  recSum += sloppyRec() + sloppyRec.call(7) + strictRec() + strictRec.call(7);
}
assert(recSum === 20 * (1 + 2 + 10 + 20), "receiver semantics: " + recSum);

console.log("spec inline leaf ok");
