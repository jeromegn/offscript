// Wave 9 Track A regression: Wasmtime eager function tables, fast indirect-call
// signature & 32-bit bounds checks, dominated table/funcref load hoisting,
// wide-call return_call_indirect trampolines, and typed-call dispatch.

function check(cond, msg) {
  if (!cond) throw new Error("FAIL: " + msg);
}

// ---- 1. Polymorphic 0..4-arg closure dispatch + nursery moving GC ----
{
  function makeCounter(seed) {
    "use strict";
    let state = seed;
    return function (a, b, c) {
      state = (state + a + (b | 0) - (c | 0)) | 0;
      return state;
    };
  }

  function sloppyAcc(a, b, c) {
    const tag = this === globalThis ? 7 : (this && this.bias ? this.bias : 1);
    return (tag + a * 2 + (b | 0) + (c | 0)) | 0;
  }

  const arrowFactory = {
    bias: 19,
    make(mult) {
      return (a, b, c) => (this.bias + a * mult + (b | 0) - (c | 0)) | 0;
    },
  };

  class Scaler {
    constructor(k) {
      this.k = k;
    }
    compute(a, b, c) {
      return (this.k * a + b - c) | 0;
    }
  }
  const scaler = new Scaler(5);
  const boundMethod = scaler.compute.bind(scaler);

  const withDefaults = (() => {
    "use strict";
    return function withDefaults(a, b = 11, c = 23) {
      return (a + b * 2 + c) | 0;
    };
  })();

  function restPoly(a, ...rest) {
    let s = a | 0;
    for (let i = 0; i < rest.length; i++) s = (s + rest[i]) | 0;
    return (s + rest.length * 10) | 0;
  }

  const callees = [
    makeCounter(3),
    sloppyAcc,
    arrowFactory.make(4),
    boundMethod,
    withDefaults,
    restPoly,
  ];

  const zeroArg = [
    () => 3,
    function () { return 5; },
    (() => { const v = 8; return () => v; })(),
  ];
  const fourArg = [
    (a, b, c, d) => (a + b + c + d) | 0,
    function (a, b, c, d) { "use strict"; return (a * 2 + b - c + d) | 0; },
    function (a, b) { return (a + b + arguments.length) | 0; },
  ];

  const ring = new Array(64);
  let polySum = 0;
  for (let i = 0; i < 9000; i++) {
    const fn = callees[i % 6];
    const f0 = zeroArg[i % 3];
    const f4 = fourArg[i % 3];
    // Allocate young objects across polymorphic calls to stress GC relocation.
    const box = { id: i, v: (i & 31) + 1 };
    ring[i & 63] = box;
    polySum = (polySum + f0() + fn(box.v, 4, 2) + fn(box.v) + f4(box.v, 3, 1, 2)) | 0;
  }

  let ringCheck = 0;
  for (let i = 0; i < 64; i++) {
    ringCheck += ring[i].v;
  }
  check(ringCheck === 1056, "ringCheck=" + ringCheck);
  console.log("poly-scalar:", polySum, ringCheck);
}

// ---- 2. Wide 5..8-arg indirect calls, narrow/wide adapters & 9-arg vector ----
{
  function wide5(a, b, c, d, e) {
    "use strict";
    return (a | 0) + (b | 0) * 2 + (c | 0) * 3 + (d | 0) * 4 + (e | 0) * 5;
  }
  const wide6Arrow = (a, b, c, d, e, f) =>
    (a | 0) + (b | 0) + (c | 0) + (d | 0) + (e | 0) + (f | 0);
  const wide7Defaults = (() => {
    "use strict";
    return function wide7Defaults(a, b, c, d = 40, e = 50, f = 60, g = 70) {
      return a + b + c + d + e + f + g;
    };
  })();
  function wide8Closure(bias) {
    return function (a, b, c, d, e, f, g, h) {
      return (
        bias +
        (a | 0) +
        (b | 0) +
        (c | 0) +
        (d | 0) +
        (e | 0) +
        (f | 0) +
        (g | 0) +
        (h | 0)
      );
    };
  }
  function narrow2(a, b) {
    "use strict";
    return a * 10 + b;
  }
  function wideRest(a, b, ...rest) {
    let total = a * 100 + b * 10 + rest.length;
    for (let i = 0; i < rest.length; i++) total += rest[i];
    return total;
  }
  function wideArgs() {
    let total = arguments.length * 1000;
    for (let i = 0; i < arguments.length; i++) total += arguments[i];
    return total;
  }

  const w8 = wide8Closure(100);
  const widePool6 = [wide6Arrow, narrow2, wideRest, wideArgs, wide7Defaults, w8];
  const widePool8 = [w8, narrow2, wideRest, wideArgs, wide5, wide7Defaults];
  const underPool3 = [wide7Defaults, w8, wide5, narrow2];

  let wideAcc = 0;
  let vecAcc = 0;
  const kept = new Array(32);
  for (let i = 0; i < 4800; i++) {
    const f6 = widePool6[i % 6];
    const f8 = widePool8[i % 6];
    const f3 = underPool3[i & 3];
    const base = (i & 7) + 1;
    // Young object live across 6-arg and 8-arg indirect dispatch.
    const live = { slot: base, tag: i };
    kept[i & 31] = live;
    wideAcc += f6(live.slot, 2, 3, 4, 5, 6);
    wideAcc += f8(live.slot, 1, 2, 3, 4, 5, 6, 7);
    // <= 4 args calling wide 5/7/8-arg targets exercises fs_wide_entry_*.
    wideAcc += f3(live.slot, 8, 9);
    // 9-arg call exercises >8-arg vector boundary alongside wide calls.
    if ((i & 15) === 0) {
      const fv = (i & 16) === 0 ? wideRest : wideArgs;
      vecAcc += fv(1, 2, 3, 4, 5, 6, 7, 8, 9);
    }
  }
  let keptSum = 0;
  for (let i = 0; i < 32; i++) keptSum += kept[i].slot;
  check(keptSum === 144, "keptSum=" + keptSum);
  console.log("wide-dispatch:", wideAcc, vecAcc, keptSum);
}

// ---- 3. Mutual tail-position dispatch & Wasm 25,000-hop return_call_indirect ----
{
  "use strict";
  let hopEven;
  let hopOdd;
  hopEven = function (n, acc) {
    if (n <= 0) return acc;
    return hopOdd(n - 1, acc + 3);
  };
  hopOdd = function (n, acc) {
    if (n <= 0) return acc;
    return hopEven(n - 1, acc + 2);
  };

  let wideEven;
  let wideOdd;
  wideEven = function (n, a, b, c, d, acc) {
    if (n <= 0) return acc + a + b + c + d;
    return wideOdd(n - 1, b, c, d, a, acc + a);
  };
  wideOdd = function (n, a, b, c, d, acc) {
    if (n <= 0) return acc + a + b + c + d;
    return wideEven(n - 1, b, c, d, a, acc + b);
  };

  let jsTailSum = 0;
  for (let r = 0; r < 200; r++) {
    jsTailSum += hopEven(60, r) + wideEven(40, 1, 2, 3, 4, 0);
  }

  // Raw Wasm module exercising 25,000-hop mutual return_call_indirect plus
  // null-slot, bad-signature, and out-of-bounds indirect call traps.
  const wasmBytes = new Uint8Array([
    0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00,
    // Type section: 0=(i32,i32)->i32, 1=(i32)->i32
    0x01, 0x0c, 0x02,
    0x60, 0x02, 0x7f, 0x7f, 0x01, 0x7f,
    0x60, 0x01, 0x7f, 0x01, 0x7f,
    // Function section: [0, 0, 1, 0]
    0x03, 0x05, 0x04, 0x00, 0x00, 0x01, 0x00,
    // Table section: funcref min=4 max=4
    0x04, 0x05, 0x01, 0x70, 0x01, 0x04, 0x04,
    // Export section: "tail"->0, "slot"->3
    0x07, 0x0f, 0x02,
    0x04, 0x74, 0x61, 0x69, 0x6c, 0x00, 0x00,
    0x04, 0x73, 0x6c, 0x6f, 0x74, 0x00, 0x03,
    // Element section: table 0 offset 0 -> [0, 1, 2] (slot 3 stays null)
    0x09, 0x09, 0x01, 0x00, 0x41, 0x00, 0x0b, 0x03, 0x00, 0x01, 0x02,
    // Code section
    0x0a, 0x48, 0x04,
    // func 0: step_a(n, acc) -> slot 1 via return_call_indirect
    0x1a, 0x00,
    0x20, 0x00, 0x45, 0x04, 0x40, 0x20, 0x01, 0x0f, 0x0b,
    0x20, 0x00, 0x41, 0x01, 0x6b,
    0x20, 0x01, 0x41, 0x03, 0x6a,
    0x41, 0x01, 0x13, 0x00, 0x00, 0x0b,
    // func 1: step_b(n, acc) -> slot 0 via return_call_indirect
    0x1a, 0x00,
    0x20, 0x00, 0x45, 0x04, 0x40, 0x20, 0x01, 0x0f, 0x0b,
    0x20, 0x00, 0x41, 0x01, 0x6b,
    0x20, 0x01, 0x41, 0x02, 0x6a,
    0x41, 0x00, 0x13, 0x00, 0x00, 0x0b,
    // func 2: id1(x)
    0x04, 0x00, 0x20, 0x00, 0x0b,
    // func 3: call_slot(slot, x) -> call_indirect (type 0)
    0x0b, 0x00, 0x20, 0x01, 0x20, 0x01, 0x20, 0x00, 0x11, 0x00, 0x00, 0x0b,
  ]);
  const wasmInst = new WebAssembly.Instance(new WebAssembly.Module(wasmBytes));
  const wasmTail = wasmInst.exports.tail(25000, 7);
  check(wasmTail === 62507, "wasmTail=" + wasmTail);

  const trapKinds = [];
  for (const badSlot of [2, 3, 9]) {
    try {
      wasmInst.exports.slot(badSlot, 5);
      trapKinds.push("no-trap");
    } catch (e) {
      check(e instanceof WebAssembly.RuntimeError, "expected RuntimeError");
      trapKinds.push("trap");
    }
  }
  console.log("tail-chains:", jsTailSum, wasmTail, trapKinds.join(","));
}

// ---- 4. Function.prototype.call / apply / Reflect.apply / .bind ----
{
  function strictSum6(a, b, c, d, e, f) {
    "use strict";
    const base = this === null ? -10 : this === undefined ? -20 : Number(this.v || this);
    return base + a + b + c + d + e + f;
  }
  function sloppyRecv(a, b) {
    const tag = this === globalThis ? 100 : Number(this.v !== undefined ? this.v : this.valueOf());
    return tag + a + b;
  }
  const boundWide = strictSum6.bind({ v: 300 }, 1, 2, 3);

  function invokeCallApply(fn6, fn2, bnd, ctx) {
    let s = 0;
    s += fn6.call(ctx, 1, 2, 3, 4, 5, 6);
    s += fn6.call(null, 1, 2, 3, 4, 5, 6);
    s += fn6.call(undefined, 1, 2, 3, 4, 5, 6);
    s += fn6.apply(ctx, [10, 20, 30, 40, 50, 60]);
    s += Reflect.apply(fn6, ctx, [2, 4, 6, 8, 10, 12]);
    s += fn2.call(null, 3, 4);
    s += fn2.call(15, 3, 4);
    s += fn2.apply(ctx, [7, 8]);
    s += bnd(4, 5, 6);
    s += bnd.call({ v: 999 }, 4, 5, 6);
    s += bnd.apply({ v: 999 }, [7, 8, 9]);
    return s;
  }

  const ctx = { v: 50 };
  let caTotal = 0;
  for (let i = 0; i < 2000; i++) {
    caTotal += invokeCallApply(strictSum6, sloppyRecv, boundWide, ctx);
  }
  console.log("call-apply-bind:", caTotal);
}

// ---- 5. Cross-realm calls & dynamic tier-up / dynamic table growth ----
{
  if (typeof $262 === "object" && typeof $262.createRealm === "function") {
    const other = $262.createRealm().global;
    const foreignNarrow = new other.Function(
      "a", "b",
      "return (this === globalThis ? 1 : 0) * 100 + a + b;",
    );
    const foreignWide = new other.Function(
      "a", "b", "c", "d", "e", "f",
      "'use strict'; return a + b + c + d + e + f;",
    );
    const foreignMakeErr = new other.Function("msg", "return new TypeError(msg);");
    for (let i = 0; i < 2000; i++) {
      check(foreignNarrow(3, 4) === 107, "foreignNarrow direct");
      check(foreignNarrow.call(null, 5, 6) === 111, "foreignNarrow call(null)");
      check(foreignWide(1, 2, 3, 4, 5, 6) === 21, "foreignWide");
    }
    const ferr = foreignMakeErr("xrealm");
    check(
      ferr instanceof other.TypeError && !(ferr instanceof TypeError),
      "cross-realm TypeError identity",
    );
  }

  // Hot polymorphic caller tiers up on initial callees FIRST, then previously
  // unpromoted callees enter the same dispatch loop and tier up mid-stream
  // (swapping their scalar & wide table slots).
  function runTierSwap(pool2, pool6, rounds) {
    let total = 0;
    for (let r = 0; r < rounds; r++) {
      const f2 = pool2[r % pool2.length];
      const f6 = pool6[r % pool6.length];
      total += f2(r & 15, 3) + f6(1, 2, 3, 4, 5, r & 7);
    }
    return total;
  }

  function coldScalarA(x, y) {
    "use strict";
    return x * 3 + y + 7;
  }
  function coldScalarB(x, y) {
    return x + y * 4 + 11;
  }
  function coldWideA(a, b, c, d, e, f) {
    "use strict";
    return a + b + c + d + e + f * 3 + 5;
  }
  function coldWideB(a, b, c, d, e, f) {
    return a * 3 + b * 2 + c + d + e + f + 9;
  }

  const pool2 = [
    (x, y) => x + y,
    function (x, y) { return x * 2 + y; },
  ];
  const pool6 = [
    (a, b, c, d, e, f) => a + b + c + d + e + f,
    function (a, b, c, d, e, f) { return a * 2 + b + c + d + e + f; },
  ];

  const beforeSwap = runTierSwap(pool2, pool6, 6000);
  pool2.push(coldScalarA, coldScalarB);
  pool6.push(coldWideA, coldWideB);
  const afterSwap = runTierSwap(pool2, pool6, 8000);

  // When the runtime dynamic compiler is attached (--link runtime), also grow
  // scalar & wide function tables dynamically via new Function / indirect eval.
  let canDynamicCompile = false;
  try {
    canDynamicCompile = Function("return 42;")() === 42;
  } catch (_) {}
  if (canDynamicCompile) {
    const dyn2 = [...pool2];
    const dyn6 = [...pool6];
    const indirectEval = globalThis.eval;
    for (let k = 1; k <= 8; k++) {
      dyn2.push(new Function("x", "y", "return x + y + " + (k * 5) + ";"));
      dyn6.push(
        new Function(
          "a", "b", "c", "d", "e", "f",
          "return a + b + c + d + e + f + " + (k * 10) + ";",
        ),
      );
    }
    dyn2.push(indirectEval("(function(x, y) { 'use strict'; return x * 3 - y; })"));
    dyn6.push(indirectEval("(function(a, b, c, d, e, f) { return a + b + c + d + e + f * 2; })"));
    const dynResult = runTierSwap(dyn2, dyn6, 6000);
    check(dynResult === 463683, "dynResult=" + dynResult);
  }

  console.log("dynamic-tier-swap:", beforeSwap, afterSwap);
}
