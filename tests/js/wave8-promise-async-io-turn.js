// Wave 8 Track C regressions:
// 1. Direct scalar await continuation dispatch & whole-program/unit async PLAIN proofs
// 2. Strict/sloppy microtask & Promise reaction scalar re-entry
// 3. Single-resolver new Promise(resolve => ...) fast path & observer fallbacks
// 4. Direct 5-8-arg wide call specialization (wide & narrow callees, arrows, methods, feedback)
// 5. Host timer / Atomics.waitAsync waiter count & cancellation invariants

function assert(cond, msg) {
  if (!cond) throw new Error("FAIL: " + msg);
}

function assertEq(actual, expected, msg) {
  if (actual !== expected) {
    throw new Error(
      "FAIL: " + msg + " (expected " + JSON.stringify(expected) + ", got " + JSON.stringify(actual) + ")"
    );
  }
}

// 1. Synchronous 5-8-arg wide calls (named, inferred arrow, lexical-this arrow, method, narrow callee, reassignment)
function testWideCalls() {
  "use strict";

  function sum5(a, b, c, d, e) {
    return a + b + c + d + e;
  }
  function sum6(a, b, c, d, e, f) {
    return a + b + c + d + e + f;
  }
  function sum7(a, b, c, d, e, f, g) {
    return a + b + c + d + e + f + g;
  }
  function sum8(a, b, c, d, e, f, g, h) {
    return a + b + c + d + e + f + g + h;
  }

  const arrow6 = (a, b, c, d, e, f) => a * 100 + b * 10 + c + d + e + f;
  const arrow8 = (a, b, c, d, e, f, g, h) => `${a}-${b}-${c}-${d}-${e}-${f}-${g}-${h}`;

  function narrow2(a, b) {
    return a + ":" + b;
  }
  function narrowArgsLen(a, b, c) {
    return a + b + c + "#" + arguments.length;
  }
  function narrowRest(a, b, ...rest) {
    return a + b + ":" + rest.join(",");
  }

  class WideContext {
    constructor(base) {
      this.base = base;
      this.arrowThis6 = (a, b, c, d, e, f) => this.base + a + b + c + d + e + f;
    }
    compute7(a, b, c, d, e, f, g) {
      return this.base + a + b + c + d + e + f + g;
    }
    push(a, b, c, d, e, f, g) {
      return this.base + a + b + c + d + e + f + g;
    }
  }

  const objMethod = {
    tag: "M",
    join6(a, b, c, d, e, f) {
      return this.tag + ":" + a + b + c + d + e + f;
    },
  };

  const ctx = new WideContext(1000);
  let total = 0;
  let trace = [];
  function step(label, val) {
    trace.push(label);
    return val;
  }

  // Warm across Tier-0 -> Tier-1/2 thresholds
  for (let i = 0; i < 120; i++) {
    total += sum5(i, 1, 2, 3, 4);
    total += sum6(i, 1, 2, 3, 4, 5);
    total += sum7(i, 1, 2, 3, 4, 5, 6);
    total += sum8(i, 1, 2, 3, 4, 5, 6, 7);
    total += arrow6(1, 2, 3, 4, 5, i & 7);
    total += ctx.compute7(i, 1, 2, 3, 4, 5, 6);
    total += ctx.arrowThis6(i, 1, 2, 3, 4, 5);
  }
  assertEq(total, 312300, "wide loop total");
  assertEq(ctx.push(1, 2, 3, 4, 5, 6, 7), 1028, "ctx.push wide method");
  assertEq(arrow8(1, 2, 3, 4, 5, 6, 7, 8), "1-2-3-4-5-6-7-8", "arrow8");
  assertEq(objMethod.join6("a", "b", "c", "d", "e", "f"), "M:abcdef", "objMethod.join6");

  // Narrow callee called with 6-8 arguments preserves evaluation order & arguments.length
  for (let i = 0; i < 80; i++) {
    trace.length = 0;
    const r = narrow2(
      step("a", 10),
      step("b", 20),
      step("c", 30),
      step("d", 40),
      step("e", 50),
      step("f", 60),
      step("g", 70)
    );
    assertEq(r, "10:20", "narrow2 result");
    assertEq(trace.join(""), "abcdefg", "narrow2 side-effect order");
    assertEq(narrowArgsLen(1, 2, 3, 4, 5, 6, 7, 8), "6#8", "narrowArgsLen with 8 args");
    assertEq(narrowRest(10, 20, 30, 40, 50, 60), "30:30,40,50,60", "narrowRest with 6 args");
  }

  // Dynamic binding & method reassignment after warmup must cleanly fall back
  let dynFn = narrow2;
  let dynOut = [];
  for (let i = 0; i < 90; i++) {
    if (i === 70) dynFn = sum6;
    dynOut.push(dynFn(1, 2, 3, 4, 5, 6));
  }
  assertEq(dynOut[0], "1:2", "dynFn before reassignment");
  assertEq(dynOut[89], 21, "dynFn after reassignment to wide sum6");

  for (let i = 0; i < 70; i++) {
    assertEq(objMethod.join6(1, 2, 3, 4, 5, 6), "M:123456", "objMethod warm");
  }
  objMethod.join6 = function (a, b, c, d, e, f) {
    return this.tag + "=" + (a + b + c + d + e + f);
  };
  assertEq(objMethod.join6(1, 2, 3, 4, 5, 6), "M=21", "objMethod after reassignment");

  console.log("wide-calls: ok");
}

// 2. Sloppy vs strict helpers for cross-strictness Promise / microtask / await checks
function makeSloppyThisProbe() {
  return function () {
    return this === globalThis ? "global" : typeof this;
  };
}

function makeStrictThisProbe() {
  "use strict";
  return function () {
    return typeof this;
  };
}

async function sloppyAsyncChain(v) {
  const a = await Promise.resolve(v + 1);
  const probe = makeSloppyThisProbe();
  const mode = probe();
  const b = await (async function () {
    "use strict";
    const sProbe = makeStrictThisProbe();
    return a + ":" + mode + ":" + sProbe();
  })();
  return b + ":" + makeSloppyThisProbe()();
}

// 3. Single-resolver new Promise(resolve => ...) fast path & all observable fallbacks
async function testNewPromiseAndReactions() {
  "use strict";

  // 3a. Hot 1-arg arrow & function executors
  let sum = 0;
  for (let i = 0; i < 120; i++) {
    const v1 = await new Promise((resolve) => resolve(i + 1));
    const v2 = await new Promise(function (resolve) {
      resolve(v1 + 2);
    });
    sum += v2;
  }
  assertEq(sum, 7500, "1-resolver loop sum");

  // 3b. 0-arg executor rejecting via throw, and throw AFTER resolve (must be ignored)
  let zeroThrew = "";
  try {
    await new Promise(() => {
      throw new Error("zero-arg-boom");
    });
  } catch (e) {
    zeroThrew = e.message;
  }
  assertEq(zeroThrew, "zero-arg-boom", "0-arg executor throw");

  const afterResolve = await new Promise((resolve) => {
    resolve("kept");
    throw new Error("ignored-after-resolve");
  });
  assertEq(afterResolve, "kept", "throw after resolve ignored");

  let beforeResolve = "";
  try {
    await new Promise((resolve) => {
      if (resolve) throw "early-reject";
      resolve("never");
    });
  } catch (e) {
    beforeResolve = e;
  }
  assertEq(beforeResolve, "early-reject", "throw before resolve rejects");

  // 3c. Explicit 2nd-arg reject must still allocate and pass reject
  let explicitRej = "";
  for (let i = 0; i < 40; i++) {
    try {
      await new Promise((resolve, reject) => {
        if (i < 0) resolve("no");
        reject("rej-" + i);
      });
    } catch (e) {
      explicitRej = e;
    }
  }
  assertEq(explicitRej, "rej-39", "2-arg reject executor");

  // 3d. Observers of arguments.length, arguments[1], rest params, default params, and Function.bind
  const lenObserved = await new Promise(function (resolve) {
    resolve(arguments.length + ":" + typeof arguments[0] + ":" + typeof arguments[1]);
  });
  assertEq(lenObserved, "2:function:function", "arguments.length and arguments[1] observer");

  let restRejected = "";
  try {
    await new Promise((resolve, ...rest) => {
      assertEq(rest.length, 1, "rest length in executor");
      assertEq(typeof rest[0], "function", "rest[0] is reject");
      rest[0]("via-rest");
    });
  } catch (e) {
    restRejected = e;
  }
  assertEq(restRejected, "via-rest", "rest param reject");

  const defObserved = await new Promise((resolve, reject = "fallback") => {
    resolve(typeof reject);
  });
  assertEq(defObserved, "function", "default param receives reject function");

  const boundExec = function (prefix, resolve, reject) {
    assertEq(typeof reject, "function", "bound reject");
    resolve(prefix + "-ok");
  }.bind(null, "bound");
  assertEq(await new Promise(boundExec), "bound-ok", "bound executor");

  // 3e. Subclass of Promise
  class CustomPromise extends Promise {}
  const sub = new CustomPromise((resolve) => resolve("sub-val"));
  assert(sub instanceof CustomPromise, "CustomPromise instanceof");
  assertEq(await sub, "sub-val", "CustomPromise await");

  // 3f. Cross-strictness .then(), .catch(), .finally(), and queueMicrotask()
  const sloppyHandler = makeSloppyThisProbe();
  const strictHandler = makeStrictThisProbe();
  const thenModes = await Promise.resolve("x")
    .then(sloppyHandler)
    .then((m1) => Promise.resolve("y").then(strictHandler).then((m2) => m1 + "/" + m2));
  assertEq(thenModes, "global/undefined", "then strict/sloppy receiver modes");

  let microModes = [];
  await new Promise((resolve) => {
    queueMicrotask(function () {
      "use strict";
      microModes.push(typeof this);
      queueMicrotask(makeSloppyThisProbe());
      queueMicrotask(() => {
        microModes.push(makeStrictThisProbe()());
        resolve();
      });
    });
  });
  assertEq(microModes.join(","), "undefined,undefined", "queueMicrotask strictness restoration");

  let finallyTrace = [];
  const finVal = await Promise.resolve("fin-ok")
    .finally(() => {
      finallyTrace.push("f1");
    })
    .then((v) => v + "!");
  assertEq(finVal, "fin-ok!", "Promise.finally value");
  assertEq(finallyTrace.join(","), "f1", "Promise.finally trace");

  console.log("promise-reactions: ok");
}

// 4. Direct await continuations, super in async methods, try/catch across await, and call-depth recovery
async function testAsyncContinuations() {
  "use strict";

  async function hop(x) {
    return x + 1;
  }

  async function multiAwait(n) {
    let acc = 0;
    for (let i = 0; i < n; i++) {
      const a = await hop(i);
      const b = await hop(a);
      acc += b;
    }
    return acc;
  }
  assertEq(await multiAwait(100), 5150, "multiAwait 100");

  // Async try/catch/finally across multiple awaits
  async function failingHop(i) {
    await hop(i);
    if (i % 2 === 1) throw new Error("odd-" + i);
    return i * 10;
  }
  let caughtAcc = 0;
  let finallyCount = 0;
  for (let i = 0; i < 20; i++) {
    try {
      caughtAcc += await failingHop(i);
    } catch (e) {
      assertEq(e.message, "odd-" + i, "async catch message");
      caughtAcc += 1;
    } finally {
      finallyCount++;
    }
  }
  assertEq(caughtAcc, 910, "async try/catch acc");
  assertEq(finallyCount, 20, "async finally count");

  // Async class method & concise object method reading super across await (protocol observer!)
  class BaseService {
    prefix() {
      return "BASE";
    }
    async compute(x) {
      const p = await hop(x);
      return "B:" + p;
    }
  }
  class ChildService extends BaseService {
    async compute(x) {
      const before = super.prefix();
      const mid = await super.compute(x);
      const after = await hop(1);
      return before + "|" + mid + "|" + super.prefix() + "|" + after;
    }
  }
  const svc = new ChildService();
  for (let i = 0; i < 30; i++) {
    assertEq(await svc.compute(5), "BASE|B:6|BASE|2", "async super across await");
  }

  const protoObj = { label: "PROTO" };
  const subObj = {
    __proto__: protoObj,
    async readSuper(v) {
      const a = await hop(v);
      return super.label + ":" + a;
    },
  };
  assertEq(await subObj.readSuper(8), "PROTO:9", "object literal async super after await");

  // Cross-strictness async chain
  assertEq(await sloppyAsyncChain(4), "5:global:undefined:global", "sloppy/strict async chain");

  // Synchronous stack overflow inside an awaited continuation must restore call budget cleanly
  async function overflowInsideAwait() {
    await hop(1);
    function inf(n) {
      return 1 + inf(n + 1);
    }
    try {
      inf(0);
    } catch (e) {
      return e instanceof RangeError ? "RangeError" : String(e);
    }
    return "no-overflow";
  }
  assertEq(await overflowInsideAwait(), "RangeError", "RangeError inside await continuation");
  assertEq(await multiAwait(20), 230, "call budget healthy after overflow in continuation");

  console.log("async-continuations: ok");
}

// 5. Timers (background long timer + short timers + clearTimeout) & Atomics.waitAsync
async function testTimersAndWaitAsync() {
  "use strict";

  let bgFired = false;
  const bg = setTimeout(() => {
    bgFired = true;
  }, 60000);

  let timerOrder = [];
  await new Promise((resolve) => {
    setTimeout(() => {
      timerOrder.push("t0");
      setTimeout(() => {
        timerOrder.push("t1");
        resolve();
      }, 0);
    }, 0);
  });
  assertEq(timerOrder.join(","), "t0,t1", "short timers fire while long timer active");
  assertEq(bgFired, false, "background timer has not fired");

  if (typeof SharedArrayBuffer === "function" && typeof Atomics?.waitAsync === "function") {
    const sab = new SharedArrayBuffer(16);
    const i32 = new Int32Array(sab);
    Atomics.store(i32, 0, 7);
    const waited = Atomics.waitAsync(i32, 0, 7);
    assertEq(waited.async, true, "waitAsync is async");
    const notified = Atomics.notify(i32, 0, 1);
    assertEq(notified, 1, "Atomics.notify woke 1 waiter");
    assertEq(await waited.value, "ok", "waitAsync promise settled to ok");
  }

  clearTimeout(bg);
  assertEq(bgFired, false, "cleared background timer never fired");
  console.log("timers-waitasync: ok");
}

async function main() {
  testWideCalls();
  await testNewPromiseAndReactions();
  await testAsyncContinuations();
  await testTimersAndWaitAsync();
  console.log("wave8c: all ok");
}

main().catch((err) => {
  console.error("UNHANDLED:", err && err.stack ? err.stack : err);
  throw err;
});
