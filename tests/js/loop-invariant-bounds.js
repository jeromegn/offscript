// A loop bound or factor that the loop never writes is tested for a Number
// once before the loop (src/loop_invariants.rs). Every other kind of value
// must keep its ordinary coercion on every iteration, at the same point.
function assert(cond, msg) {
  if (!cond) throw new Error("FAIL: " + msg);
}

function count(n) {
  let c = 0;
  for (let i = 0; i < n; i++) c++;
  return c;
}
function countDown(n) {
  let c = 0;
  for (let i = 10; n < i; i--) c++;
  return c;
}
function countLe(n) {
  let c = 0;
  for (let i = 0; i <= n; i++) c++;
  return c;
}
function countGe(n) {
  let c = 0;
  for (let i = 10; i >= n; i--) c++;
  return c;
}

// 1. Numbers of every kind.
assert(count(0) === 0 && count(1) === 1 && count(1000) === 1000, "small integers");
assert(count(2.5) === 3 && count(-3) === 0 && count(-0) === 0, "fractions, negatives, -0");
assert(count(NaN) === 0 && count(1e-300) === 1, "NaN and tiny");
assert(count(600000000.5 - 599999990) === 11, "a computed double");
assert(countDown(3) === 7 && countDown(9.5) === 1 && countDown(NaN) === 0, "bound on the left");
assert(countLe(4) === 5 && countGe(7) === 4 && countLe(-1) === 0, "<= and >=");
// Outside the small-integer range (a heap Number).
function countFrom(n) {
  let c = 0;
  for (let i = 1073741820; i < n; i++) c++;
  return c;
}
assert(countFrom(1073741830) === 10 && countFrom(4294967296 - 3221225466) === 10, "large integers");

// 2. Other primitives coerce as before.
assert(count("7") === 7 && count(" 3 ") === 3 && count("x") === 0, "strings");
assert(count(true) === 1 && count(false) === 0 && count(null) === 0, "booleans and null");
assert(count(undefined) === 0 && count() === 0, "undefined");
assert(count(5n) === 5 && countDown(7n) === 3, "BigInt");
let symbolSteps = 0;
try {
  for (let i = 0; i < Symbol.iterator; i++) symbolSteps++;
} catch (error) {
  assert(error instanceof TypeError, "Symbol comparison throws TypeError");
  symbolSteps += 100;
}
assert(symbolSteps === 100, "Symbol bound throws before the first iteration");
function countSymbol(n) {
  let c = 0;
  try {
    for (let i = 0; i < n; i++) c++;
  } catch (error) {
    return error instanceof TypeError ? -1 - c : -1000;
  }
  return c;
}
assert(countSymbol(Symbol("s")) === -1 && countSymbol(4) === 4, "Symbol parameter");

// 3. An object's valueOf runs on every comparison, in order.
let calls = 0;
const five = { valueOf() { calls++; return 5; } };
assert(count(five) === 5 && calls === 6, "valueOf once per test");
calls = 0;
assert(countDown(five) === 5 && calls === 6, "valueOf with the bound on the left");
// A bound whose value changes between tests.
let next = 3;
const shrinking = { valueOf() { return next--; } };
assert(count(shrinking) === 2, "valueOf result changes");
// valueOf that throws part of the way through.
let limit = 0;
const throwing = { valueOf() { if (++limit > 3) throw new RangeError("stop"); return 10; } };
let reached = 0;
try {
  for (let i = 0; i < throwing; i++) reached = i + 1;
} catch (error) {
  assert(error instanceof RangeError && error.message === "stop", "valueOf's own error");
  reached += 100;
}
assert(reached === 103 && limit === 4, "side effects up to the throwing test");
// toString and Symbol.toPrimitive.
assert(count({ toString() { return "4"; } }) === 4, "toString");
let hints = "";
assert(count({ [Symbol.toPrimitive](hint) { hints += hint[0]; return 2; } }) === 2 && hints === "nnn", "toPrimitive hint");
assert(count([3]) === 3 && count([]) === 0 && count({}) === 0, "arrays and plain objects");
assert(count(new Number(3)) === 3 && count(new String("2")) === 2, "wrappers");

// 4. The same function sees different kinds of bound.
const kinds = [3, "3", 3n, { valueOf: () => 3 }, 3.0, [3], true, null, undefined, 2.5, new Number(3)];
let total = 0;
for (let round = 0; round < 50; round++) {
  for (const kind of kinds) total += count(kind);
}
assert(total === 50 * (3 + 3 + 3 + 3 + 3 + 3 + 1 + 0 + 0 + 3 + 3), "mixed kinds " + total);

// 5. A bound the loop writes is not invariant.
function shrink(n) {
  let c = 0;
  for (let i = 0; i < n; i++) { c++; if (i === 2) n = 4; }
  return c;
}
assert(shrink(100) === 4 && shrink(2) === 2, "bound assigned in the loop");
function grow(n) {
  let c = 0;
  for (let i = 0; i < n; i++) { c++; if (n < 6) n++; }
  return c;
}
assert(grow(1) === 6 && grow(0) === 0, "bound incremented in the loop");
function retype(n) {
  let c = 0;
  for (let i = 0; i < n; i++) { c++; if (i === 1) n = "5"; if (i === 3) n = { valueOf: () => 6 }; }
  return c;
}
assert(retype(100) === 6, "bound changes kind in the loop");
// Written in the outer loop only: tested again before each inner loop.
function triangle(rows) {
  let c = 0;
  let width = 0;
  for (let r = 0; r < rows; r++) {
    width = r % 2 ? String(r) : r;
    for (let i = 0; i < width; i++) c++;
  }
  return c;
}
assert(triangle(6) === 15 && triangle("6") === 15, "inner bound written by the outer loop");
function square(n, m) {
  let c = 0;
  for (let i = 0; i < n; i++) for (let j = 0; j < m; j++) c++;
  return c;
}
assert(square(30, 40) === 1200 && square("3", { valueOf: () => 4 }) === 12 && square(3, NaN) === 0, "two invariant bounds");

// 6. Bindings a loop can change without a visible assignment.
function captured(n) {
  let c = 0;
  const lower = () => { n = 3; };
  for (let i = 0; i < n; i++) { c++; if (i === 1) lower(); }
  return c;
}
assert(captured(50) === 3, "bound changed through a closure");
function aliased(n) {
  let c = 0;
  for (let i = 0; i < n; i++) { c++; if (i === 1) arguments[0] = 4; }
  return c;
}
assert(aliased(50) === 4, "bound changed through arguments");
// (A bound changed by direct eval is checked with the linked CLI: this
// runner compiles whole modules, which have no eval.)
function scoped(n) {
  let c = 0;
  const holder = { n: 4 };
  with (holder) {
    for (let i = 0; i < n; i++) { c++; if (i === 1) holder.n = 3; }
  }
  return c;
}
assert(scoped(50) === 3, "bound read through with");
var globalBound = 6;
function overGlobal() {
  let c = 0;
  for (let i = 0; i < globalBound; i++) { c++; if (i === 1) globalBound = 3; }
  return c;
}
assert(overGlobal() === 3, "global bound changed in the loop");

// 7. Suspended functions.
function* yielding(n) {
  for (let i = 0; i < n; i++) yield i;
}
assert([...yielding(4)].join() === "0,1,2,3" && [...yielding("2")].join() === "0,1", "generator");
function* yieldingObject(n) {
  for (let i = 0; i < n; i++) { const sent = yield i; if (sent) n = sent; }
}
const it = yieldingObject(100);
it.next(); it.next();
assert(it.next(3).value === 2 && it.next().done === true, "generator bound replaced between resumptions");
let asyncTotal = -1;
async function awaiting(n) {
  let c = 0;
  for (let i = 0; i < n; i++) { await null; c += i; }
  return c;
}
awaiting(5).then(v => { asyncTotal = v; });

// 8. Arithmetic with an invariant factor.
function scale(n, k) {
  let s = 0;
  for (let i = 0; i < n; i++) s += i * k;
  return s;
}
assert(scale(5, 2) === 20 && scale(5, 0.5) === 5 && scale(5, "3") === 30, "invariant multiplier");
assert(Number.isNaN(scale(3, undefined)) && scale(3, null) === 0, "undefined and null multipliers");
assert(Object.is(scale(1, -0), 0) && Object.is(0 * -1, -0), "signed zero");
calls = 0;
assert(scale(4, five) === 30 && calls === 4, "multiplier valueOf per iteration");
let bigintError = "";
try { scale(3, 2n); } catch (error) { bigintError = error.constructor.name; }
assert(bigintError === "TypeError", "Number * BigInt throws");
function offset(n, d) {
  let s = 0;
  for (let i = 0; i < n; i++) s += (i - d) / d;
  return s;
}
assert(offset(4, 2) === -1 && offset(4, "2") === -1 && Number.isNaN(offset(2, 0)) && offset(3, 0.5) === 3, "invariant subtrahend and divisor");
function minus(n, d) {
  let s = 0;
  for (let i = 0; i < n; i++) s += d - i;
  return s;
}
assert(minus(4, 10) === 34 && minus(4, "10") === 34 && minus(2, { valueOf: () => 1 }) === 1, "factor on the left");

// 9. Equality with an invariant operand.
function firstEqual(n, target) {
  for (let i = 0; i < n; i++) if (i === target) return i;
  return -1;
}
function firstLoose(n, target) {
  for (let i = 0; i < n; i++) if (i == target) return i;
  return -1;
}
function countUnequal(n, target) {
  let c = 0;
  for (let i = 0; i < n; i++) { if (i !== target) c++; if (i != target) c += 10; }
  return c;
}
assert(firstEqual(10, 4) === 4 && firstEqual(10, "4") === -1 && firstEqual(10, 4.5) === -1, "strict equality");
assert(firstEqual(10, NaN) === -1 && firstEqual(3, -0) === 0 && firstEqual(10, 4n) === -1, "strict equality edge values");
assert(firstLoose(10, "4") === 4 && firstLoose(10, 4n) === 4 && firstLoose(10, null) === -1, "loose equality");
assert(firstLoose(10, { valueOf: () => 6 }) === 6 && firstLoose(2, false) === 0 && firstLoose(2, true) === 1, "loose equality coercions");
assert(countUnequal(5, 2) === 44 && countUnequal(5, "2") === 45 && countUnequal(3, undefined) === 33, "inequalities");
// The Boolean used as a value.
function flags(n, target) {
  const out = [];
  for (let i = 0; i < n; i++) out.push(i < target, i === target);
  return out.join();
}
assert(flags(2, 1) === "true,false,false,true" && flags(2, "1") === "true,false,false,false", "comparison results as values");

// 10. A longer left operand, and a bound used after the loop.
function stride(n, k) {
  let c = 0;
  for (let i = 0; i * 2 + 1 < n; i++) c += k;
  return c + ":" + typeof n + ":" + n;
}
assert(stride(7, 1) === "3:number:7" && stride("7", 2) === "6:string:7", "longer comparison operand");

// 11. Hot enough to be promoted.
let hot = 0;
for (let round = 0; round < 3000; round++) hot += count(round % 7) + count("2") + scale(3, round % 3);
assert(hot === 3000 * 2 + 9000 + 8994, "hot " + hot);

(async () => {
  for (let tick = 0; tick < 20; tick++) await null;
  assert(asyncTotal === 10, "async function bound " + asyncTotal);
  console.log("loop-invariant bounds ok", calls, hot, total);
})();
