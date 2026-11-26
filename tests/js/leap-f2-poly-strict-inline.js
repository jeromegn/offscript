// Regression tests for Leap F2 polymorphic direct calls, strict/sloppy
// transitions, argument evaluation order, Error.stack, and spec_inline.

function assertEq(actual, expected, msg) {
  if (actual !== expected) {
    throw new Error((msg || "mismatch") + ": got " + actual + ", expected " + expected);
  }
}

function assertThrows(fn, ErrorCtor, msg) {
  let threw = false;
  try {
    fn();
  } catch (e) {
    threw = true;
    if (!(e instanceof ErrorCtor)) {
      throw new Error((msg || "wrong error") + ": got " + e + ", expected " + ErrorCtor.name);
    }
  }
  if (!threw) {
    throw new Error((msg || "expected throw") + ": did not throw " + ErrorCtor.name);
  }
}

// 1. 2-target polymorphic class & literal methods + 3rd target + rebinding + non-callable
(function testPoly2Methods() {
  "use strict";
  class Adder {
    constructor(v) { this.v = v; }
    step(n) { return this.v + n; }
  }
  class Subber {
    constructor(v) { this.v = v; }
    step(n) { return this.v - n; }
  }
  class Doubler {
    constructor(v) { this.v = v; }
    step(n) { return (this.v + n) * 2; }
  }

  function runMethods(list) {
    let acc = 0;
    for (let i = 0; i < list.length; i++) {
      acc += list[i].step(i & 7);
    }
    return acc;
  }

  const pair = [new Adder(10), new Subber(20), new Adder(30), new Subber(40)];
  // i=0: 10+0=10, i=1: 20-1=19, i=2: 30+2=32, i=3: 40-3=37 => 98
  assertEq(runMethods(pair), 98, "poly2 class methods");

  // Megamorphic 3rd target at the exact same call site
  const triple = [new Adder(10), new Subber(20), new Doubler(5)];
  // 10+0 + (20-1) + (5+2)*2 = 10 + 19 + 14 = 43
  assertEq(runMethods(triple), 43, "poly2 -> 3rd target fallback");

  // Rebind method on one instance
  const mutated = new Adder(10);
  mutated.step = function (n) { return this.v * 10 + n; };
  assertEq(runMethods([mutated, new Subber(20)]), 100 + 19, "rebound method");

  // Non-callable property throws TypeError AFTER evaluating argument expression
  const bad = { v: 1, step: 123 };
  let argRan = 0;
  assertThrows(() => {
    for (let i = 0; i < 1; i++) {
      bad.step((argRan++, i & 7));
    }
  }, TypeError, "non-callable method throws");
  assertEq(argRan, 1, "method arg evaluated before non-callable TypeError");
})();

// 2. 2-target polymorphic callbacks (ternary & if/else branches)
(function testPoly2Callbacks() {
  "use strict";
  function fAdd(a, b) { return a + b; }
  function fMul(a, b) { return a * b; }
  function fSub(a, b) { return a - b; }

  function runTernary(n) {
    let s = 0;
    for (let i = 0; i < n; i++) {
      const fn = (i & 1) === 0 ? fAdd : fMul;
      s += fn(i & 7, (i + 1) & 3);
    }
    return s;
  }
  // i=0: 0+1=1, i=1: 1*2=2, i=2: 2+3=5, i=3: 3*0=0 => 8
  assertEq(runTernary(4), 8, "poly2 ternary callbacks");

  function runIfElse(n, extra) {
    let s = 0;
    for (let i = 0; i < n; i++) {
      let fn;
      if ((i & 1) === 0) fn = fAdd;
      else fn = fMul;
      if (extra && i === 2) fn = extra;
      s += fn(i + 2, 3);
    }
    return s;
  }
  // i=0: 2+3=5, i=1: 3*3=9, i=2: 4-3=1, i=3: 5*3=15 => 30
  assertEq(runIfElse(4, fSub), 30, "poly2 if/else + 3rd override");
})();

// 3. Exact left-to-right argument evaluation order
(function testArgEvalOrder() {
  "use strict";
  function combine(a, b, c) {
    return a * 100 + b * 10 + c;
  }
  function runEvalOrder() {
    let out = 0;
    for (let i = 0; i < 4; i++) {
      let x = i + 1;
      // arg0 reads x (i+1), arg1 mutates x to (i+5), arg2 reads mutated x + 1
      out += combine(x, (x = i + 5), x + 1);
    }
    return out;
  }
  // i=0: 1*100 + 5*10 + 6 = 156
  // i=1: 2*100 + 6*10 + 7 = 267
  // i=2: 3*100 + 7*10 + 8 = 378
  // i=3: 4*100 + 8*10 + 9 = 489 => sum = 1290
  assertEq(runEvalOrder(), 1290, "left-to-right arg mutation order");

  // Receiver captured BEFORE argument mutates the receiver variable
  const log = [];
  const o1 = { id: 1, m(a, b) { log.push("m:" + this.id + ":" + a + ":" + b); return this.id + a + b; } };
  const o2 = { id: 2, m(a, b) { log.push("m:" + this.id + ":" + a + ":" + b); return this.id + a + b; } };
  let cur = o1;
  let r = 0;
  for (let i = 0; i < 2; i++) {
    r += cur.m((cur = o2, log.push("a1:" + i), i + 1), (log.push("a2:" + i), i + 10));
  }
  // iter 0: receiver o1 (id=1), a1=1, a2=10 => 12
  // iter 1: receiver o2 (id=2), a1=2, a2=11 => 15 => total 27
  assertEq(r, 27, "receiver evaluated before args mutate var");
  assertEq(log.join("|"), "a1:0|a2:0|m:1:1:10|a1:1|a2:1|m:2:2:11", "exact receiver/arg/call order");

  // Throwing during arg evaluation aborts remaining args and call
  let called = false;
  function neverCall(a, b) { called = true; return a + b; }
  let secondRan = false;
  assertThrows(() => {
    for (let i = 0; i < 1; i++) {
      neverCall((() => { throw new RangeError("arg1"); })(), (secondRan = true, 2));
    }
  }, RangeError, "arg1 throw");
  assertEq(secondRan, false, "arg2 did not run after arg1 threw");
  assertEq(called, false, "callee did not run after arg1 threw");
})();

// 4. Strict <-> Sloppy transitions (including throws across flips)
(function testStrictSloppyTransitions() {
  const frozen = Object.freeze({ x: 1 });

  function sloppyReturnThis() {
    return this;
  }
  function sloppyWriteFrozen(n) {
    frozen.x = n;
    return frozen.x;
  }
  function sloppyThrows() {
    throw new Error("from-sloppy");
  }
  function strictReturnThis() {
    "use strict";
    return this;
  }
  function strictWriteFrozen(n) {
    "use strict";
    frozen.x = n;
    return frozen.x;
  }
  function strictThrows() {
    "use strict";
    throw new Error("from-strict");
  }
  function agnosticAdd(a, b) {
    return a + b;
  }

  // Strict caller invoking sloppy callees
  (function strictCaller() {
    "use strict";
    for (let i = 0; i < 10; i++) {
      assertEq(sloppyReturnThis(), globalThis, "strict->sloppy bare this is globalThis");
      const boxed = sloppyReturnThis.call(42);
      assertEq(typeof boxed, "object", "strict->sloppy primitive this boxed");
      assertEq(boxed.valueOf(), 42, "strict->sloppy boxed value");
      assertEq(sloppyWriteFrozen(i + 2), 1, "strict->sloppy frozen write ignored");
      assertEq(agnosticAdd(i, 3), i + 3, "strict->agnostic");
    }
    try {
      sloppyThrows();
    } catch (e) {
      assertEq(e.message, "from-sloppy", "caught sloppy throw");
    }
    // Caller must STILL be strict after catching exception across flip!
    assertThrows(() => { frozen.x = 99; }, TypeError, "strict caller stays strict after sloppy throw");
  })();

  // Sloppy caller invoking strict callees
  (function sloppyCaller() {
    for (let i = 0; i < 10; i++) {
      assertEq(strictReturnThis(), undefined, "sloppy->strict bare this is undefined");
      assertEq(strictReturnThis.call(42), 42, "sloppy->strict primitive this unboxed");
      assertThrows(() => strictWriteFrozen(i + 2), TypeError, "sloppy->strict frozen write throws");
      assertEq(agnosticAdd(i, 4), i + 4, "sloppy->agnostic");
    }
    try {
      strictThrows();
    } catch (e) {
      assertEq(e.message, "from-strict", "caught strict throw");
    }
    // Caller must STILL be sloppy after catching exception across flip!
    frozen.x = 99;
    assertEq(frozen.x, 1, "sloppy caller stays sloppy after strict throw");
  })();
})();

// 5. Spec-inlined closures, bitwise ops, boolean args, deopt bailouts & Error.stack
(function testSpecInlineClosuresAndStack() {
  "use strict";
  const MASK = 7;
  let bias = 3;

  function hasFlag(v, flag) {
    return (v & MASK) === flag;
  }
  function pick(obj, useA) {
    return useA ? obj.a + bias : obj.b - bias;
  }
  function bitMix(a, b) {
    return ((a & 15) | ((b ^ 5) << 1)) + (a >>> 1) + (~b);
  }

  let acc = 0;
  const obj = { a: 10, b: 20 };
  for (let i = 0; i < 200; i++) {
    if (hasFlag(i, 3)) acc += 1;
    acc += pick(obj, (i & 1) === 0);
    acc += bitMix(i & 31, i & 7);
  }
  // Verify against non-inlined direct JS reference
  let expected = 0;
  for (let i = 0; i < 200; i++) {
    if ((i & 7) === 3) expected += 1;
    expected += ((i & 1) === 0) ? (10 + 3) : (20 - 3);
    const a = i & 31, b = i & 7;
    expected += ((a & 15) | ((b ^ 5) << 1)) + (a >>> 1) + (~b);
  }
  assertEq(acc, expected, "spec_inline closures + bitwise + bool args");

  // Mutating captured `bias` is immediately observed by inlined closure!
  bias = 10;
  assertEq(pick(obj, true), 20, "inlined closure observes mutated captured let");
  assertEq(pick(obj, false), 10, "inlined closure else arm observes mutated let");

  // Deopt bailout with non-number / valueOf object
  let voCalls = 0;
  const weird = { valueOf() { voCalls++; return 11; } };
  assertEq(hasFlag(weird, 3), true, "hasFlag deopt valueOf");
  assertEq(voCalls, 1, "valueOf ran once");

  // Error.stack preserves callee names on throwing leaves & poly2 targets
  function throwingLeaf(x) {
    if (x < 0) throw new Error("boom-leaf");
    return x + 1;
  }
  function targetAlpha(x) {
    if (x === 99) throw new Error("boom-alpha");
    return x + 1;
  }
  function targetBeta(x) {
    if (x === 99) throw new Error("boom-beta");
    return x + 2;
  }

  function runThrowingLeaf(n) {
    let s = 0;
    for (let i = 0; i < n; i++) {
      s += throwingLeaf(i === n - 1 ? -1 : i);
    }
    return s;
  }
  try {
    runThrowingLeaf(5);
    throw new Error("should have thrown");
  } catch (e) {
    assertEq(e.message, "boom-leaf", "leaf error message");
    assertEq(String(e.stack).includes("throwingLeaf"), true, "stack includes throwingLeaf: " + e.stack);
  }

  function runThrowingPoly(useAlpha) {
    let s = 0;
    for (let i = 0; i < 3; i++) {
      const fn = useAlpha ? targetAlpha : targetBeta;
      s += fn(i === 2 ? 99 : i);
    }
    return s;
  }
  try {
    runThrowingPoly(true);
    throw new Error("should have thrown alpha");
  } catch (e) {
    assertEq(e.message, "boom-alpha", "alpha error message");
    assertEq(String(e.stack).includes("targetAlpha"), true, "stack includes targetAlpha: " + e.stack);
  }
  try {
    runThrowingPoly(false);
    throw new Error("should have thrown beta");
  } catch (e) {
    assertEq(e.message, "boom-beta", "beta error message");
    assertEq(String(e.stack).includes("targetBeta"), true, "stack includes targetBeta: " + e.stack);
  }
})();

console.log("leap-f2-poly-strict-inline ok");
