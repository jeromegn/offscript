"use strict";
// Regression test for Lane B2:
// - short-circuit `||`, `&&`, and `?:` truthiness unboxing (chained, nested,
//   negated, Boolean(), dropped statement-position, and value-preserving)
// - `== null` / `!= null` across all JS value kinds
// - `ref.i31 -> cast_ref_to_i32_bool` / `logical_not` elision
// - mutated top-level `var`/`let` counters, SMI boundaries, shadowing, and
//   `undefined`-valued constants.

function assertEq(actual, expected, label) {
  if (!Object.is(actual, expected)) {
    throw new Error(label + ": expected " + String(expected) + ", got " + String(actual));
  }
}

// 1. Short-circuit `||` / `&&` / `?:` truthiness across all edge values
const edgeValues = [
  0,
  -0,
  "",
  ("ab" + "cd").slice(4),
  NaN,
  null,
  undefined,
  false,
  0n,
  true,
  1,
  -1,
  "x",
  {},
  [],
  1n,
  function () {},
];
const expectedTruth = [
  false, false, false, false, false, false, false, false, false,
  true, true, true, true, true, true, true, true,
];

function checkShortCircuitChains(vals) {
  const j = "";
  let skipCount = 0;
  let truthyPairs = 0;
  let negatedCount = 0;
  let condCount = 0;
  let dropCalls = 0;
  function bump(ret) { dropCalls++; return ret; }

  for (let round = 0; round < 20; round++) {
    for (let i = 0; i < vals.length; i++) {
      const e = vals[i];
      // Exact Preact `_renderToString` line-1 pattern:
      // `if (null == e || !0 === e || !1 === e || e === j)`
      const skip = (null == e || !0 === e || !1 === e || e === j);
      const expectedSkip = (e === null || e === undefined || e === true || e === false || e === "");
      assertEq(skip, expectedSkip, "skip value at " + i);
      if (null == e || !0 === e || !1 === e || e === j) {
        skipCount++;
      }

      // Negated chain: `!(a || b)` and `!(a && b)`
      if (!(e == null || e === false || e === "")) {
        negatedCount++;
      }

      // Nested `(a || b) && (c || d)`
      const a = e;
      const b = vals[(i + 1) % vals.length];
      const expectedOr = expectedTruth[i] || expectedTruth[(i + 1) % vals.length];
      const expectedAnd = expectedTruth[i] && expectedTruth[(i + 1) % vals.length];
      assertEq(Boolean(a || b), expectedOr, "Boolean(a||b) " + i);
      assertEq(Boolean(a && b), expectedAnd, "Boolean(a&&b) " + i);
      if (a || b) truthyPairs++;
      assertEq(!(a || b), !expectedOr, "!(a||b) " + i);
      assertEq(!(a && b), !expectedAnd, "!(a&&b) " + i);
      if (a && b) truthyPairs++;
      assertEq(Boolean(a ? b : e), expectedTruth[i] ? expectedTruth[(i + 1) % vals.length] : expectedTruth[i], "cond " + i);
      if (a ? b : e) condCount++;

      // Value-preserving `||` / `&&` must NOT collapse to booleans:
      const preservedOr = a || "fallback";
      assertEq(preservedOr, expectedTruth[i] ? a : "fallback", "preservedOr " + i);
      const preservedAnd = a && "rhs";
      assertEq(preservedAnd, expectedTruth[i] ? "rhs" : a, "preservedAnd " + i);

      // Statement-position dropped `&&` / `||` (exact `createVNode` pattern):
      // `null == o && null != l.vnode && l.vnode(e)`
      const before = dropCalls;
      (null == e && e !== true && bump(1));
      assertEq(dropCalls - before, (e === null || e === undefined) ? 1 : 0, "drop && short-circuit " + i);
      const before2 = dropCalls;
      (null != e || bump(2));
      assertEq(dropCalls - before2, (e === null || e === undefined) ? 1 : 0, "drop || short-circuit " + i);
    }
  }
  return [skipCount, truthyPairs, negatedCount, condCount, dropCalls].join(",");
}

// 2. Mutated top-level counters, SMI overflow/underflow, and undefined constants
const UNDEF_CONST = undefined;
let undefSettled;
var u;
function makeNode(o) {
  var e = { __v: null == o ? ++u : o, u: UNDEF_CONST, u2: undefSettled };
  return null == o && null != hooks.vnode && hooks.vnode(e), e;
}
function shadowUser() {
  var u = 100;
  return function () { return ++u; };
}
function catchShadow(flag) {
  try {
    if (flag) throw "caught";
    return ++u;
  } catch (u) {
    return u;
  }
}
const hooks = { vnode: null };
u = 0;

const sh = shadowUser();
assertEq(sh(), 101, "shadow 1");
assertEq(sh(), 102, "shadow 2");
assertEq(u, 0, "outer u untouched by shadow");

let vSum = 0;
for (let i = 0; i < 50; i++) {
  const n = makeNode(null);
  assertEq(n.u, undefined, "UNDEF_CONST");
  assertEq(n.u2, undefined, "undefSettled");
  vSum += n.__v;
}
assertEq(u, 50, "u after 50 makeNode");
assertEq(catchShadow(true), "caught", "catch shadow");
assertEq(catchShadow(false), 51, "catch non-throw inc");

// SMI boundary overflow & underflow
u = 536870910;
assertEq(makeNode(null).__v, 536870911, "max SMI");
assertEq(makeNode(null).__v, 536870912, "max SMI + 1 heap Number");
assertEq(makeNode(null).__v, 536870913, "heap Number + 1");
u = -536870911;
assertEq(--u, -536870912, "min SMI");
assertEq(--u, -536870913, "min SMI - 1 heap Number");

console.log(checkShortCircuitChains(edgeValues));
console.log("vnode", vSum, u);

function readHoisted() { return hoisted; }
function updateHoisted() { return ++hoisted; }
assertEq(readHoisted(), undefined, "hoisted var");
var hoisted = 0;
assertEq(updateHoisted(), 1, "hoisted var update");

function readLexical() { return lexical; }
function updateLexical() { return ++lexical; }
function writeLexical(value) { lexical = value; }
let earlyRead = false;
let earlyWrite = false;
try { readLexical(); } catch (error) { earlyRead = error instanceof ReferenceError; }
try { writeLexical(3); } catch (error) { earlyWrite = error instanceof ReferenceError; }
assertEq(earlyRead, true, "lexical read before initialization");
assertEq(earlyWrite, true, "lexical write before initialization");
let lexical = 6;
assertEq(updateLexical(), 7, "lexical update");
writeLexical(undefined);
assertEq(readLexical(), undefined, "initialized lexical containing undefined");
writeLexical(11n);
assertEq(updateLexical(), 12n, "BigInt update");

function nullish(value) { return null == value || value === false; }
if (typeof document !== "undefined" && document.all !== undefined) {
  assertEq(nullish(document.all), true, "document.all is loosely nullish");
  assertEq(Boolean(document.all), false, "document.all is falsy");
}
