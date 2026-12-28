// Wave 7 Track D: Direct promoted-unit Function.prototype.call lowering.
const N = 40;
const out = [];
function warm(fn, arg) {
  let last;
  for (let i = 0; i < N; i++) last = fn(arg);
  return last;
}
function attempt(fn) {
  try { return fn(); } catch (e) { return e.constructor.name; }
}
function report(name, ...vals) {
  out.push(name + ": " + vals.join(" "));
}

// 1. Arities 0..6 (0..5 forwarded args), strict & sloppy receivers, primitive boxing.
{
  const strictCollect = (() => {
    "use strict";
    return function strictCollect(...xs) {
      const t = this === undefined ? "undef" : this === null ? "null" : (this && this.id ? this.id : typeof this + ":" + String(this));
      return t + "[" + xs.length + "]:" + xs.join(",");
    };
  })();
  function sloppyCollect(a, b, c, d, e) {
    const t = this === globalThis ? "global" : (this && this.id ? this.id : typeof this + ":" + this.valueOf());
    return t + "[" + arguments.length + "]:" + [a, b, c, d, e].slice(0, arguments.length).join(",");
  }
  const ctx = { id: "C" };

  const c0 = f => f.call();
  const c1 = f => f.call(ctx);
  const c2 = f => f.call(ctx, 1);
  const c2Lit = f => f.call(ctx, "lit");
  const c3 = f => f.call(ctx, 1, 2);
  const c4 = f => f.call(ctx, 1, 2, 3);
  const c5 = f => f.call(ctx, 1, 2, 3, 4);
  const c6 = f => f.call(ctx, 1, 2, 3, 4, 5);

  report(
    "strict-arities",
    warm(c0, strictCollect),
    warm(c1, strictCollect),
    warm(c2, strictCollect),
    warm(c2Lit, strictCollect),
    warm(c3, strictCollect),
    warm(c4, strictCollect),
    warm(c5, strictCollect),
    warm(c6, strictCollect),
  );
  report(
    "sloppy-arities",
    warm(c0, sloppyCollect),
    warm(c1, sloppyCollect),
    warm(c2, sloppyCollect),
    warm(c2Lit, sloppyCollect),
    warm(c3, sloppyCollect),
    warm(c4, sloppyCollect),
    warm(c5, sloppyCollect),
    warm(c6, sloppyCollect),
  );
}

// 2. Cross-strictness (strict->sloppy with primitive/null/undefined boxing, sloppy->strict).
{
  function sloppyThis(x) {
    return (this === globalThis ? "global" : typeof this + ":" + this.valueOf()) + ":" + x;
  }
  const strictThis = (() => {
    "use strict";
    return function strictThis(x) {
      return typeof this + ":" + String(this) + ":" + x;
    };
  })();
  function fromStrict(fn, recv, x) {
    "use strict";
    return fn.call(recv, x);
  }
  function fromSloppy(fn, recv, x) {
    return fn.call(recv, x);
  }
  report(
    "cross-strict",
    warm(() => fromStrict(sloppyThis, undefined, 1)),
    warm(() => fromStrict(sloppyThis, null, 2)),
    warm(() => fromStrict(sloppyThis, 42, 3)),
    warm(() => fromStrict(sloppyThis, "hi", 4)),
    warm(() => fromSloppy(strictThis, undefined, 5)),
    warm(() => fromSloppy(strictThis, null, 6)),
    warm(() => fromSloppy(strictThis, 42, 7)),
    warm(() => fromSloppy(strictThis, "hi", 8)),
  );
}

// 3. Arrow & bound functions across arities.
{
  const lexical = { tag: "LEX" };
  const makeArrow = function () {
    return (a, b, c, d) => this.tag + ":" + [a, b, c, d].filter(v => v !== undefined).join(",");
  };
  const arrow = makeArrow.call(lexical);
  const target = function (a, b, c) {
    return (this && this.tag ? this.tag : "none") + ":" + [a, b, c].filter(v => v !== undefined).join(",");
  };
  const bound = target.bind({ tag: "BND" }, "p0");
  const other = { tag: "OTHER" };

  report(
    "arrow-bound",
    warm(f => f.call(), arrow),
    warm(f => f.call(other, 1), arrow),
    warm(f => f.call(other, 1, 2), arrow),
    warm(f => f.call(other, 1, 2, 3, 4), arrow),
    warm(f => f.call(), bound),
    warm(f => f.call(other, "a"), bound),
    warm(f => f.call(other, "a", "b"), bound),
  );
}

// 4. Callable Proxy: get trap on 'call', apply trap, and both traps.
{
  const base = function (x, y) { return (this && this.k ? this.k : "?") + ":" + x + ":" + y; };
  const getLog = [];
  const pGet = new Proxy(base, {
    get(t, k, r) {
      getLog.push(String(k));
      if (k === "call") {
        return function (thisArg, x, y) { return "trapGet(" + thisArg.k + "," + x + "," + y + ")"; };
      }
      return Reflect.get(t, k, r);
    },
  });
  const pApply = new Proxy(base, {
    apply(t, th, args) {
      return "trapApply(" + Reflect.apply(t, th, args) + ")";
    },
  });
  const bothLog = [];
  const pBoth = new Proxy(base, {
    get(t, k, r) { bothLog.push(String(k)); return Reflect.get(t, k, r); },
    apply(t, th, args) { return "trapBoth(" + Reflect.apply(t, th, args) + ")"; },
  });
  const ctx = { k: "K" };
  const invoke2 = (f, t, a, b) => f.call(t, a, b);
  // Warm on normal function first, then hit Proxies at the same site!
  const w0 = warm(() => invoke2(base, ctx, 1, 2));
  const r1 = invoke2(pGet, ctx, 3, 4);
  const r2 = invoke2(pApply, ctx, 5, 6);
  const r3 = invoke2(pBoth, ctx, 7, 8);
  report("proxy", w0, r1, getLog.join(","), r2, r3, bothLog.join(","));
}

// 5. Own fn.call property (compact & dictionary) and unrelated own properties.
{
  function withProp(x) { return this.v + x; }
  withProp.extra = 100;
  function withOwnCall(x) { return this.v + x; }
  withOwnCall.call = function (t, x) { return "own:" + t.v + ":" + x; };
  function withDictOwnCall(x) { return this.v + x; }
  for (let i = 0; i < 80; i++) withDictOwnCall["k" + i] = i;
  withDictOwnCall.call = function (t, x) { return "dict:" + t.v + ":" + x; };
  function withDictNoCall(x) { return this.v + x; }
  for (let i = 0; i < 80; i++) withDictNoCall["k" + i] = i;

  const ctx = { v: 10 };
  const run1 = (f, t, x) => f.call(t, x);
  const a0 = warm(() => run1(withProp, ctx, 5));
  const a1 = run1(withOwnCall, ctx, 6);
  const a2 = run1(withDictOwnCall, ctx, 7);
  const a3 = run1(withDictNoCall, ctx, 8);
  // Add own .call AFTER warming on withProp!
  withProp.call = function (t, x) { return "added:" + t.v + ":" + x; };
  const a4 = run1(withProp, ctx, 9);
  delete withProp.call;
  const a5 = run1(withProp, ctx, 11);
  report("own-call", a0, a1, a2, a3, a4, a5);
}

// 6. Subclass of Function overriding .call (via SubFn.prototype / Object.setPrototypeOf).
{
  class SubFn extends Function {}
  SubFn.prototype.call = function (t, x) { return "sub:" + t.v + ":" + x; };
  class PlainSubFn extends Function {}
  const sub = function (x) { return this.v + x; };
  Object.setPrototypeOf(sub, SubFn.prototype);
  const plainSub = function (x) { return this.v + x; };
  Object.setPrototypeOf(plainSub, PlainSubFn.prototype);
  const ctx = { v: 20 };
  const run = (f, t, x) => f.call(t, x);
  const s0 = warm(() => run(plainSub, ctx, 2));
  const s1 = run(sub, ctx, 3);
  report("subclass", s0, s1);
}

// 7. Evaluation order: side-effecting arguments mutating Function.prototype.call and fn.call!
{
  const origCall = Function.prototype.call;
  function target(x) { return (this && this.id ? this.id : "?") + ":" + x; }
  const ctx = { id: "E" };

  // 7a. Mutating Function.prototype.call in arg0 must NOT affect the current call,
  //     because Get(target, "call") runs BEFORE ArgumentListEvaluation!
  const customProtoCall = function (t, x) { return "mutProto:" + t.id + ":" + x; };
  const runMutProto = (f) => f.call((Function.prototype.call = customProtoCall, ctx), 1);
  const e1 = runMutProto(target);
  const e2 = target.call(ctx, 2);
  Function.prototype.call = origCall;
  const e3 = target.call(ctx, 3);

  // 7b. Mutating fn.call in arg0 must NOT affect the current call either.
  function target2(x) { return this.id + ":" + x; }
  const runMutOwn = (f) => f.call((f.call = function (t, x) { return "mutOwn:" + t.id + ":" + x; }, ctx), 4);
  const e4 = runMutOwn(target2);
  const e5 = target2.call(ctx, 5);

  // 7c. Getter on Function.prototype.call.
  let getterHits = 0;
  Object.defineProperty(Function.prototype, "call", {
    get() { getterHits++; return origCall; },
    configurable: true,
  });
  const e6 = target.call(ctx, 6);
  Object.defineProperty(Function.prototype, "call", {
    value: origCall, writable: true, enumerable: false, configurable: true,
  });
  const e7 = warm(() => target.call(ctx, 7));

  report("eval-order", e1, e2, e3, e4, e5, e6, getterHits, e7);
}

// 8. Non-callable receivers & Function.prototype.call.call(123).
{
  const objWithCall = { call: Function.prototype.call };
  const callIt = (x, t, a) => x.call(t, a);
  const dummy = function (a) { return a; };
  warm(() => callIt(dummy, null, 1));
  report(
    "non-callable",
    attempt(() => (123).call(null, 1)),
    attempt(() => callIt(123, null, 1)),
    attempt(() => callIt(null, null, 1)),
    attempt(() => callIt(undefined, null, 1)),
    attempt(() => Function.prototype.call.call(123)),
    attempt(() => Function.prototype.call.call(123, null, 1)),
    attempt(() => objWithCall.call(null, 1)),
  );
}

// 9. Recursive fn.call stack overflow (RangeError) + budget recovery + Error.stack.
{
  function recCall(n) { return recCall.call(null, n + 1); }
  const err = attempt(() => recCall(0));
  function afterOverflow(x) { return x + 1; }
  const recovered = warm(() => afterOverflow.call(null, 41));

  function boomTarget(x) { throw new Error("boom:" + x); }
  function boomCaller(f, x) { return f.call(null, x); }
  let stackOk = false;
  try {
    boomCaller(boomTarget, 99);
  } catch (e) {
    const s = String(e.stack);
    stackOk = e.message === "boom:99" && s.includes("boomTarget") && s.includes("boomCaller");
  }
  report("overflow-stack", err, recovered, stackOk);
}

// 10. hasOwnProperty.call / propertyIsEnumerable.call (literal & dynamic) + polymorphic site.
{
  const hasOwn = Object.prototype.hasOwnProperty;
  const propEnum = Object.prototype.propertyIsEnumerable;
  const o = { a: 1 };
  Object.defineProperty(o, "hidden", { value: 2, enumerable: false });
  const kA = "a";
  const kH = "hidden";
  const kM = "missing";
  const h1 = warm(() => hasOwn.call(o, "a"));
  const h2 = warm(() => hasOwn.call(o, kA));
  const h3 = warm(() => hasOwn.call(o, kM));
  const h4 = warm(() => propEnum.call(o, "a"));
  const h5 = warm(() => propEnum.call(o, kH));

  // Polymorphic site rotating through strict, sloppy, arrow, bound, own-call, and hasOwnProperty.
  const polySite = (f, t, x) => f.call(t, x);
  const fStrict = (() => { "use strict"; return function (x) { return "S:" + this.v + ":" + x; }; })();
  function fSloppy(x) { return "L:" + this.v + ":" + x; }
  const fArrow = (x) => "A:" + x;
  const fBound = fStrict.bind({ v: 99 });
  const fOwn = function (x) { return x; };
  fOwn.call = function (t, x) { return "O:" + t.v + ":" + x; };
  const fns = [fStrict, fSloppy, fArrow, fBound, fOwn, hasOwn];
  const polyOut = [];
  for (let round = 0; round < 20; round++) {
    for (let i = 0; i < fns.length; i++) {
      const res = polySite(fns[i], { v: i, a: 1 }, "a");
      if (round === 19) polyOut.push(String(res));
    }
  }
  report("own-queries-poly", h1, h2, h3, h4, h5, polyOut.join("|"));
}

// 11. Webpack/CJS module wrapper factory.call(exports, module, exports, require).
{
  function runFactory(factory, mod, req) {
    return factory.call(mod.exports, mod, mod.exports, req);
  }
  function facA(module, exports, require) {
    exports.val = require("x") + (this === exports ? 1 : 0);
    return exports.val;
  }
  function facB(module, exports, require) {
    module.exports.val = require("y") * 2 + (this === exports ? 1 : 0);
    return module.exports.val;
  }
  const req = name => (name === "x" ? 10 : 20);
  let sum = 0;
  for (let i = 0; i < N; i++) {
    const mod = { exports: {} };
    sum += runFactory(i & 1 ? facA : facB, mod, req);
  }
  report("webpack-factory", sum);
}

for (const line of out) console.log(line);
