"use strict";
// Inline fast guards for dynamic operators (truthiness, loose nullish,
// typeof predicates & typeof kind, i31 immediate comparisons, string-literal
// strict/loose equality, and branch relational/equality helpers).

function assertEq(actual, expected, label) {
  if (actual !== expected) {
    throw new Error(label + ": expected " + String(expected) + ", got " + String(actual));
  }
}

const dynEmpty = ("ab" + "cd").slice(4);
const dynClass = "class" + "Name";
const dynSameLen = "class" + "NamX";
const sym = Symbol("tag");
const fnArrow = () => 1;
function fnDecl() { return 2; }
class Cls {}
function* genFn() { yield 1; }
async function* agenFn() { yield 1; }
function makeArgs() { return arguments; }

const values = [
  undefined,
  null,
  false,
  true,
  0,
  -0,
  1,
  -42,
  536870911,
  -536870912,
  536870912,
  NaN,
  "",
  dynEmpty,
  "className",
  dynClass,
  dynSameLen,
  "0",
  0n,
  7n,
  sym,
  {},
  { toString() { return "className"; } },
  [],
  [1],
  fnArrow,
  fnDecl,
  Cls,
  Promise.resolve(1),
  makeArgs(1, 2),
  genFn(),
  agenFn(),
];

const expectedTruthy = [
  false, false, false, true,
  false, false, true, true, true, true, true, false,
  false, false, true, true, true, true,
  false, true, true,
  true, true, true, true,
  true, true, true, true, true, true, true,
];

const expectedTypeof = [
  "undefined", "object", "boolean", "boolean",
  "number", "number", "number", "number", "number", "number", "number", "number",
  "string", "string", "string", "string", "string", "string",
  "bigint", "bigint", "symbol",
  "object", "object", "object", "object",
  "function", "function", "function", "object", "object", "object", "object",
];

// Large function (> 200 Wasm instructions) + hot inner loops so both flat
// and loop call-site guard budgets trigger.
function exerciseAll(list) {
  let truthyBits = 0;
  let nullishCount = 0;
  let fnCount = 0;
  let objCount = 0;
  let undefCount = 0;
  let trueImm = 0;
  let falseImm = 0;
  let nullImm = 0;
  let emptyLit = 0;
  let classStrict = 0;
  let classLoose = 0;
  let kindMatches = 0;

  for (let round = 0; round < 20; round++) {
    for (let i = 0; i < list.length; i++) {
      const v = list[i];
      const t = v ? 1 : 0;
      const nt = !v ? 0 : 1;
      if (t !== nt || Boolean(v) !== expectedTruthy[i]) {
        throw new Error("truthiness mismatch at " + i);
      }
      if (round === 0 && t) truthyBits |= (1 << (i & 30));

      const isNullish = (v == null);
      const notNullish = (v != null);
      const isUndefLoose = (v == undefined);
      if (isNullish !== !notNullish || isNullish !== isUndefLoose) {
        throw new Error("nullish mismatch at " + i);
      }
      if (isNullish !== (i === 0 || i === 1)) {
        throw new Error("nullish value mismatch at " + i);
      }
      if (isNullish) nullishCount++;

      const tf = typeof v;
      if (tf !== expectedTypeof[i]) {
        throw new Error("typeof kind mismatch at " + i + ": " + tf);
      }
      if ((typeof v === "function") !== (tf === "function")) throw new Error("typeof fn " + i);
      if ((typeof v === "object") !== (tf === "object")) throw new Error("typeof obj " + i);
      if ((typeof v === "undefined") !== (tf === "undefined")) throw new Error("typeof undef " + i);
      if ((typeof v === "string") !== (tf === "string")) throw new Error("typeof str " + i);
      if ((typeof v === "boolean") !== (tf === "boolean")) throw new Error("typeof bool " + i);
      if ((typeof v === "number") !== (tf === "number")) throw new Error("typeof num " + i);
      if ((typeof v === "symbol") !== (tf === "symbol")) throw new Error("typeof sym " + i);
      if ((typeof v === "bigint") !== (tf === "bigint")) throw new Error("typeof bigint " + i);
      if (typeof v === "never_exists") throw new Error("typeof unknown " + i);

      if (typeof v === "function") fnCount++;
      if (typeof v === "object") objCount++;
      if (typeof v === "undefined") undefCount++;
      if ("object" == tf || "function" == tf || "string" == tf) kindMatches++;

      if (v === true) trueImm++;
      if (v === false) falseImm++;
      if (v === null) nullImm++;
      if (v === "") emptyLit++;
      if (v === "className") classStrict++;
      if (v == "className") classLoose++;
    }
  }

  return [
    nullishCount,
    fnCount,
    objCount,
    undefCount,
    trueImm,
    falseImm,
    nullImm,
    emptyLit,
    classStrict,
    classLoose,
    kindMatches,
    truthyBits !== 0,
  ].join(",");
}

assertEq(exerciseAll(values), "40,60,180,20,20,20,20,40,40,60,360,true", "exerciseAll");

// Single-evaluation side-effect checks on complex (non-local) operands inside
// a large caller (> 600 Wasm instructions) so both loop and flat fast guards trigger.
function checkSideEffects() {
  let hits = 0;
  function step(val) { hits++; return val; }

  let acc = 0;
  for (let i = 0; i < 10; i++) {
    if (step({ a: 1 })) acc++;
    if (step([1, 2])) acc++;
    if (step("nonempty")) acc++;
    if (!step("")) acc++;
    if (step(dynClass)) acc++;
    if (!step(dynEmpty)) acc++;
    if (step(1)) acc++;
    if (!step(0)) acc++;
    if (step(null) == null) acc++;
    if (step(undefined) == null) acc++;
    if (step("x") != null) acc++;
    if (typeof step(fnDecl) === "function") acc++;
    if (typeof step(fnArrow) === "function") acc++;
    if (typeof step("div") !== "function") acc++;
    if (step(true) === true) acc++;
    if (step(false) === false) acc++;
    if (step(null) === null) acc++;
    if (step("") === "") acc++;
    if (step("className") === "className") acc++;
    if (step(dynClass) === "className") acc++;
    if (step(dynSameLen) !== "className") acc++;
    if (step({ toString() { return "lit"; } }) == "lit") acc++;
  }
  // Flat (outside loop) guard sites in the same > 600-insn function:
  if (step({ flat: 1 })) acc++;
  if (step([3])) acc++;
  if (step("flat")) acc++;
  if (!step(dynEmpty)) acc++;
  if (step(null) == null) acc++;
  if (typeof step(fnDecl) === "function") acc++;
  if (typeof step({}) !== "function") acc++;
  if (step(true) === true) acc++;
  if (step("") === "") acc++;
  if (step("className") === "className") acc++;
  assertEq(hits, 230, "operand evaluated once per guard");
  assertEq(acc, 230, "all side-effect guards taken");
}
checkSideEffects();

// Branch equality & relational fast helpers (small ints, -0/+0, NaN, floats, objects).
function checkBranchComparisons() {
  const nums = [-536870913, -536870912, -1, -0, 0, 1, 42, 536870911, 536870912, NaN];
  let eq = 0, lt = 0, le = 0, gt = 0, ge = 0;
  for (let i = 0; i < nums.length; i++) {
    for (let j = 0; j < nums.length; j++) {
      const a = nums[i], b = nums[j];
      if (a === b) eq++;
      if (a < b) lt++;
      if (a <= b) le++;
      if (a > b) gt++;
      if (a >= b) ge++;
    }
  }
  // 9 non-NaN values equal themselves + (-0 === +0 and +0 === -0) = 11.
  assertEq(eq, 11, "strict_equal branch");
  assertEq(lt, 35, "less_than branch");
  assertEq(le, 46, "less_than_or_equal branch");
  assertEq(gt, 35, "greater_than branch");
  assertEq(ge, 46, "greater_than_or_equal branch");
}
checkBranchComparisons();

console.log("inline-dynamic-guards ok");
