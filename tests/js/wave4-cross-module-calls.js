// Wave 4A: cross-module & late-bound direct JS calls + arrow late binding.
// Exercises monomorphic & bimorphic calls, arrows ignoring/capturing lexical
// `this`, arity under/over-application, promotion-order inversion, dynamic
// callee replacement, strict/sloppy crossings, constructors, and error stacks.
function check(cond, msg) {
  if (!cond) throw new Error('FAIL: ' + msg);
}

// Simulated module namespaces (distinct factories/closures + promotion waves).
const modB = (() => {
  'use strict';
  function fast(a, b) { return a + b; }
  function withDefault(a, b = 10) { return a + b; }
  function oneArg(a) { return a * 3; }
  function countArgs(a) { return a + arguments.length * 100; }
  const statArrow = (x) => x * 4;
  const holder = {
    tag: 'MODB',
    bias: 50,
    make() {
      return (x) => this.tag + ':' + (this.bias + x);
    },
  };
  const lexArrow = holder.make();
  const obj = {
    scale: 7,
    method(x) { return this.scale * x; },
  };
  function Point(x, y) {
    this.x = x;
    this.y = y;
  }
  class ClassPoint {
    constructor(x, y) {
      this.x = x;
      this.y = y;
    }
    sum() { return this.x + this.y; }
  }
  class ColorPoint extends ClassPoint {
    constructor(x, y, color) {
      super(x, y);
      this.color = color;
    }
  }
  function boom(x) {
    if (x < 0) throw new Error('boom:' + x);
    return x + 1;
  }
  function strictWrite(o) {
    o.v = 9;
    return o.v;
  }
  return {
    fast, withDefault, oneArg, countArgs, statArrow, lexArrow, obj,
    Point, ClassPoint, ColorPoint, boom, strictWrite,
  };
})();

const modC = (() => {
  'use strict';
  function other(a, b) { return a * b; }
  const altArrow = (x) => x * 5;
  return { other, altArrow };
})();

function sloppyWrite(o) {
  o.v = 9;
  return o.v;
}

// Callers designed to heat up FIRST while callees are called infrequently,
// exercising promotion-order inversion and late rebinding once callees heat.
const modA = (() => {
  'use strict';
  function callMono(a, b, go) { return go ? modB.fast(a, b) : 0; }
  function callUnder(x, go) { return go ? modB.withDefault(x) : 0; }
  function callOver(x, go) { return go ? modB.oneArg(x, 99, 100) : 0; }
  function callArgs(x, go) { return go ? modB.countArgs(x, 1, 2) : 0; }
  function callStatArrow(x, go) { return go ? modB.statArrow(x) : 0; }
  function callLexArrow(x, go) { return go ? modB.lexArrow(x) : ''; }
  function callLexAsMethod(fake, x, go) { return go ? fake.fn(x) : ''; }
  function callMethod(o, x, go) { return go ? o.method(x) : 0; }
  function callBimorphic(f, x, go) { return go ? f(x) : 0; }
  function callDynamic(f, a, b, go) { return go ? f(a, b) : 0; }
  function callCtor(x, y, go) { return go ? new modB.Point(x, y) : null; }
  function callClassCtor(x, y, go) { return go ? new modB.ClassPoint(x, y) : null; }
  function callDerivedCtor(x, y, c, go) { return go ? new modB.ColorPoint(x, y, c) : null; }
  function callBoom(x, go) { return go ? modB.boom(x) : 0; }
  function strictCaller(f, o, go) { return go ? f(o) : 0; }
  return {
    callMono, callUnder, callOver, callArgs, callStatArrow, callLexArrow,
    callLexAsMethod, callMethod, callBimorphic, callDynamic,
    callCtor, callClassCtor, callDerivedCtor, callBoom, strictCaller,
  };
})();

function sloppyCaller(f, o, go) {
  return go ? f(o) : 0;
}

const fakeHost = { tag: 'WRONG', bias: -999, fn: modB.lexArrow };
const frozen = Object.freeze({ v: 1 });

// Phase 1: Heat callers FIRST while keeping callee calls minimal (1-2 calls).
for (let i = 0; i < 600; i++) {
  const go = i === 0;
  check(modA.callMono(2, 3, go) === (go ? 5 : 0), 'phase1 mono');
  check(modA.callUnder(5, go) === (go ? 15 : 0), 'phase1 under');
  check(modA.callOver(4, go) === (go ? 12 : 0), 'phase1 over');
  check(modA.callArgs(7, go) === (go ? 307 : 0), 'phase1 args');
  check(modA.callStatArrow(6, go) === (go ? 24 : 0), 'phase1 statArrow');
  check(modA.callLexArrow(4, go) === (go ? 'MODB:54' : ''), 'phase1 lexArrow');
  check(modA.callLexAsMethod(fakeHost, 4, go) === (go ? 'MODB:54' : ''), 'phase1 lexAsMethod');
  check(modA.callMethod(modB.obj, 3, go) === (go ? 21 : 0), 'phase1 method');
  check(modA.callBimorphic(i === 0 ? modB.statArrow : modC.altArrow, 3, i < 2) === (i === 0 ? 12 : i === 1 ? 15 : 0), 'phase1 bimorphic');
  check(modA.callDynamic(modB.fast, 2, 3, go) === (go ? 5 : 0), 'phase1 dynamic');
  const p1 = modA.callCtor(1, 2, go);
  check(go ? (p1.x === 1 && p1.y === 2) : p1 === null, 'phase1 ctor');
  const p2 = modA.callClassCtor(3, 4, go);
  check(go ? (p2.x === 3 && p2.y === 4 && p2.sum() === 7) : p2 === null, 'phase1 classCtor');
  const p3 = modA.callDerivedCtor(5, 6, 'red', go);
  check(go ? (p3.x === 5 && p3.y === 6 && p3.color === 'red' && p3.sum() === 11) : p3 === null, 'phase1 derivedCtor');
  check(modA.callBoom(2, go) === (go ? 3 : 0), 'phase1 boom');
  check(modA.strictCaller(sloppyWrite, frozen, go) === (go ? 1 : 0), 'phase1 strict->sloppy');
  check(sloppyCaller(sloppyWrite, frozen, go) === (go ? 1 : 0), 'phase1 sloppy->sloppy');
}

// Phase 2: Heat callees heavily so they promote SECOND (triggering late rebinding).
for (let i = 0; i < 1500; i++) {
  check(modB.fast(i, 1) === i + 1, 'phase2 fast');
  check(modB.withDefault(i) === i + 10, 'phase2 withDefault');
  check(modB.oneArg(i) === i * 3, 'phase2 oneArg');
  check(modB.countArgs(i, 1, 2) === i + 300, 'phase2 countArgs');
  check(modB.statArrow(i) === i * 4, 'phase2 statArrow');
  check(modB.lexArrow(i) === 'MODB:' + (50 + i), 'phase2 lexArrow');
  check(modB.obj.method(i) === 7 * i, 'phase2 method');
  check(modC.other(i, 2) === i * 2, 'phase2 other');
  check(modC.altArrow(i) === i * 5, 'phase2 altArrow');
  const p = new modB.Point(i, i + 1);
  check(p.x === i && p.y === i + 1, 'phase2 Point');
  const cp = new modB.ClassPoint(i, 2);
  check(cp.sum() === i + 2, 'phase2 ClassPoint');
  const dp = new modB.ColorPoint(i, 3, 'blue');
  check(dp.sum() === i + 3 && dp.color === 'blue', 'phase2 ColorPoint');
  check(modB.boom(i) === i + 1, 'phase2 boom');
  check(sloppyWrite(frozen) === 1, 'phase2 sloppyWrite');
}

// Phase 3: Run callers hot against now-promoted callees + verify fallbacks.
let fn = modB.fast;
let dynSum = 0;
for (let i = 0; i < 1500; i++) {
  check(modA.callMono(i, 5, true) === i + 5, 'phase3 mono');
  check(modA.callUnder(i, true) === i + 10, 'phase3 under');
  check(modA.callOver(i, true) === i * 3, 'phase3 over');
  check(modA.callArgs(i, true) === i + 300, 'phase3 args');
  check(modA.callStatArrow(i, true) === i * 4, 'phase3 statArrow');
  check(modA.callLexArrow(i, true) === 'MODB:' + (50 + i), 'phase3 lexArrow');
  check(modA.callLexAsMethod(fakeHost, i, true) === 'MODB:' + (50 + i), 'phase3 lexAsMethod');
  check(modA.callMethod(modB.obj, i, true) === 7 * i, 'phase3 method');
  const bi = (i & 1) === 0 ? modB.statArrow : modC.altArrow;
  check(modA.callBimorphic(bi, i, true) === i * ((i & 1) === 0 ? 4 : 5), 'phase3 bimorphic');
  if (i === 750) fn = modC.other;
  dynSum += modA.callDynamic(fn, i, 2, true);
  const p1 = modA.callCtor(i, i + 1, true);
  check(p1.x === i && p1.y === i + 1, 'phase3 ctor');
  const p2 = modA.callClassCtor(i, 2, true);
  check(p2.sum() === i + 2, 'phase3 classCtor');
  const p3 = modA.callDerivedCtor(i, 3, 'green', true);
  check(p3.sum() === i + 3 && p3.color === 'green', 'phase3 derivedCtor');
  check(modA.callBoom(i, true) === i + 1, 'phase3 boom');
}
// Verify dynamic mid-loop replacement sum:
// i=0..749: (i + 2), i=750..1499: (i * 2)
let expectedDyn = 0;
for (let i = 0; i < 1500; i++) expectedDyn += i < 750 ? (i + 2) : (i * 2);
check(dynSum === expectedDyn, 'phase3 dynamic replacement sum');

// Non-callable fallback & strict/sloppy crossing checks.
let nonCallableThrew = false;
try { modA.callDynamic(123, 1, 2, true); } catch (e) { nonCallableThrew = e instanceof TypeError; }
check(nonCallableThrew, 'non-callable throws TypeError');

let strictThrew = false;
try { sloppyCaller(modB.strictWrite, frozen, true); } catch (e) { strictThrew = e instanceof TypeError; }
check(strictThrew, 'sloppy -> strict frozen write throws TypeError');
check(modA.strictCaller(sloppyWrite, frozen, true) === 1, 'strict -> sloppy frozen write returns 1');

// Throwing call stack frame accuracy.
let boomErr = null;
try { modA.callBoom(-7, true); } catch (e) { boomErr = e; }
check(boomErr instanceof Error && boomErr.message === 'boom:-7', 'boom error message');
check(typeof boomErr.stack === 'string' && boomErr.stack.includes('boom') && boomErr.stack.includes('callBoom'), 'boom stack frames');

console.log('wave4 cross-module calls ok');
