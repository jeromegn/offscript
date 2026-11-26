// Regression tests for Leap F2 scope/environment optimizations:
// - for (let i ...) loop-capture closures (continue/break/throw/nested/mutation)
// - uncaptured non-root block and try/catch scopes
// - TDZ checks (read/write/typeof/hoisted fn/pre-init vs post-init closures)
// - const write TypeError with exact RHS evaluation order
// - direct eval and with deopt bailouts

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

// 1. for (let i ...) per-iteration capture closures
(function testForLetLoopCaptures() {
  "use strict";
  const fns = [];
  for (let i = 0; i < 8; i++) {
    fns.push(() => i);
  }
  for (let k = 0; k < 8; k++) {
    assertEq(fns[k](), k, "basic for-let capture " + k);
  }

  // Per-iteration independent mutation
  const getters = [];
  const incers = [];
  for (let i = 0; i < 5; i++) {
    getters.push(() => i);
    incers.push((d) => { i += d; return i; });
  }
  assertEq(incers[2](10), 12, "mutated slot 2");
  assertEq(getters[2](), 12, "slot 2 observes mutation");
  assertEq(getters[1](), 1, "slot 1 unaffected");
  assertEq(getters[3](), 3, "slot 3 unaffected");

  // continue, break, and nested for-let closures
  const pairs = [];
  for (let i = 0; i < 5; i++) {
    if (i === 1) continue;
    if (i === 4) break;
    for (let j = 0; j < 3; j++) {
      if (j === 1) continue;
      pairs.push(() => i * 10 + j);
    }
  }
  assertEq(pairs.map((f) => f()).join(","), "0,2,20,22,30,32", "nested for-let continue/break");

  // Closure captured in loop init/update expressions
  const inits = [];
  for (let i = 0, peek = () => i; i < 4; i++) {
    inits.push([peek, () => i]);
  }
  assertEq(inits[0][0](), 0, "init closure sees iteration 0");
  assertEq(inits[3][1](), 3, "body closure sees iteration 3");

  // Exception inside for-let loop preserves already-captured iterations
  const beforeThrow = [];
  try {
    for (let i = 0; i < 5; i++) {
      beforeThrow.push(() => i);
      if (i === 2) throw new Error("stop");
    }
  } catch (e) {
    assertEq(e.message, "stop", "caught loop throw");
  }
  assertEq(beforeThrow.map((f) => f()).join(","), "0,1,2", "captures before throw");
})();

// 2. Uncaptured non-root block & try/catch scopes
(function testUncapturedBlockAndTryCatch() {
  "use strict";
  let sum = 0;
  for (let i = 0; i < 50; i++) {
    {
      const a = i + 1;
      let b = a * 2;
      sum += b;
    }
    {
      let a = i + 3;
      const b = a - 1;
      sum += b;
    }
    try {
      if ((i & 1) === 0) throw i + 5;
      sum += 1;
    } catch (e) {
      let localE = e;
      e = e + 100;
      sum += localE + (e - 100);
    }
  }
  // Check exact arithmetic:
  // block1: sum_{0..49} 2*(i+1) = 2550
  // block2: sum_{0..49} (i+2) = 1325
  // try/catch: 25 odd iterations (+25) + 25 even iterations 2*(2k+5) = 2*(2*300 + 125) = 1450
  assertEq(sum, 2550 + 1325 + 25 + 1450, "uncaptured block + try/catch sum");

  // Catch variable does not leak or clobber outer let of same name
  let err = "outer";
  try {
    throw "inner";
  } catch (err) {
    assertEq(err, "inner", "catch shadows outer");
    err = "mutated";
    assertEq(err, "mutated", "catch mutable");
  }
  assertEq(err, "outer", "outer unchanged after catch");
})();

// 3. TDZ checks: read, write, typeof, pre-init closures vs post-init closures
(function testTDZ() {
  "use strict";

  // Direct read before init
  assertThrows(() => {
    function f() {
      const r = x;
      let x = 1;
      return r;
    }
    f();
  }, ReferenceError, "direct read TDZ");

  // Direct write before init
  assertThrows(() => {
    function f() {
      x = 2;
      let x = 1;
    }
    f();
  }, ReferenceError, "direct write TDZ");

  // typeof before init
  assertThrows(() => {
    function f() {
      const t = typeof x;
      let x = 1;
      return t;
    }
    f();
  }, ReferenceError, "typeof TDZ");

  // Closure created BEFORE let init MUST keep TDZ check until init runs
  function preInitClosure() {
    const read = () => val;
    const write = (v) => { val = v; };
    assertThrows(() => read(), ReferenceError, "closure read before init");
    assertThrows(() => write(9), ReferenceError, "closure write before init");
    let val = 41;
    assertEq(read(), 41, "closure read after init");
    write(42);
    assertEq(read(), 42, "closure read after write");
  }
  preInitClosure();

  // Hoisted function declaration reading outer let before and after init
  function hoistedReader() {
    function peek() { return target; }
    assertThrows(() => peek(), ReferenceError, "hoisted fn before init");
    let target = "ready";
    assertEq(peek(), "ready", "hoisted fn after init");
  }
  hoistedReader();

  // Post-init closure (TDZ provably dead) still works properly across calls
  function postInitClosure() {
    const base = 100;
    let acc = 5;
    const add = (n) => { acc += n; return base + acc; };
    assertEq(add(3), 108, "post-init closure 1");
    assertEq(add(7), 115, "post-init closure 2");
  }
  postInitClosure();

  // Loop-body block let must re-enter TDZ on EVERY iteration
  let tdzHits = 0;
  for (let i = 0; i < 3; i++) {
    const peek = () => fresh;
    try {
      peek();
    } catch (e) {
      if (e instanceof ReferenceError) tdzHits++;
    }
    let fresh = i * 10;
    assertEq(peek(), i * 10, "fresh after init iter " + i);
  }
  assertEq(tdzHits, 3, "loop block let re-enters TDZ every iteration");

  // Uncaptured block let re-enters TDZ on every iteration
  let uncapturedTdzHits = 0;
  for (let i = 0; i < 3; i++) {
    {
      try {
        if (i >= 0) {
          void uncaptured;
        }
      } catch (e) {
        if (e instanceof ReferenceError) uncapturedTdzHits++;
      }
      let uncaptured = i + 1;
      assertEq(uncaptured, i + 1, "uncaptured after init");
    }
  }
  assertEq(uncapturedTdzHits, 3, "uncaptured block let TDZ every iteration");
})();

// 4. const write TypeError & exact RHS evaluation order
(function testConstWrites() {
  "use strict";
  const log = [];
  const k = 10;
  assertThrows(() => {
    k = (log.push("direct-rhs"), 20);
  }, TypeError, "direct const write");
  assertEq(log.join(","), "direct-rhs", "RHS evaluated before const TypeError");
  assertEq(k, 10, "const unchanged");

  // Captured const write from closure
  const cLog = [];
  const cap = 7;
  const badWrite = () => {
    cap = (cLog.push("closure-rhs"), 99);
  };
  assertThrows(badWrite, TypeError, "closure const write");
  assertEq(cLog.join(","), "closure-rhs", "closure RHS evaluated before const TypeError");
  assertEq(cap, 7, "captured const unchanged");

  // Compound assignment and ++ on const
  assertThrows(() => {
    cap += (cLog.push("compound-rhs"), 1);
  }, TypeError, "const compound assign");
  assertEq(cLog.join(","), "closure-rhs,compound-rhs", "compound RHS evaluated");
})();

// 5. Direct eval (when dynamic compiler is available) and with bailouts
(function testEvalAndWithBailouts() {
  // Whole-module execution has no dynamic compiler; linked CLI/unit runs execute direct eval.
  var indirectEval = globalThis.eval;
  if (typeof indirectEval === "function") {
    indirectEval(`
      (function withEval() {
        let a = 10;
        var b = 20;
        const c = 30;
        const readA = () => a;
        eval("a = 15; b = 25;");
        if (a !== 15) throw new Error("eval mutated let: " + a);
        if (readA() !== 15) throw new Error("closure observes eval mutation");
        if (b !== 25) throw new Error("eval mutated var: " + b);
        if (eval("a + b + c") !== 70) throw new Error("eval reads outer bindings");
        let threw = false;
        try { eval("c = 99"); } catch (e) { threw = e instanceof TypeError; }
        if (!threw) throw new Error("eval const write should throw TypeError");
      })();
    `);
  }

  // Sloppy `with` shadowing outer let/const and inner closures
  function withScope() {
    let x = 1;
    const y = 2;
    const obj = { x: 100 };
    let inner;
    with (obj) {
      x = 200;
      inner = () => x + y;
      assertEq(inner(), 202, "with closure sees obj.x + outer y");
    }
    assertEq(x, 1, "outer x untouched by with");
    assertEq(obj.x, 200, "obj.x mutated by with");
    obj.x = 300;
    assertEq(inner(), 302, "escaped with closure still tracks obj.x");
  }
  withScope();
})();

console.log("leap-f2-scopes-tdz ok");
