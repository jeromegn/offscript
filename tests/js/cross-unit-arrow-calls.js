// Cross-unit & same-unit arrow call convention, unit-local trampolines,
// streamlined direct guards, and pure leaf budget elision.
function check(cond, msg) {
  if (!cond) throw new Error('FAIL: ' + msg);
}
function throwsType(fn) {
  try { fn(); } catch (e) { return e instanceof TypeError; }
  return false;
}
function repeat(fn, n) {
  const count = n || 2500;
  for (let i = 0; i < count; i++) fn(i);
}

// 1. Lexical `this` across bare calls, method calls, and multiple closures.
function makeLexicalArrows(tag, base) {
  const holder = {
    tag,
    base,
    build() {
      const a0 = () => this.tag + ':' + this.base;
      const a1 = (x) => this.tag + ':' + (this.base + x);
      const a2 = (x, y) => this.tag + ':' + (this.base + x * y);
      const a3 = (x, y, z) => this.tag + ':' + (this.base + x + y + z);
      const a4 = (a, b, c, d) => this.tag + ':' + (this.base + a + b + c + d);
      const a6 = (a, b, c, d, e, f) => this.tag + ':' + (this.base + a + b + c + d + e + f);
      return { a0, a1, a2, a3, a4, a6 };
    },
  };
  return holder.build();
}

const g1 = makeLexicalArrows('A', 10);
const g2 = makeLexicalArrows('B', 100);

function callBare1(f, x) { return f(x); }
function callBare0(f) { return f(); }
function callBare2(f, x, y) { return f(x, y); }
function callBare3(f, x, y, z) { return f(x, y, z); }
function callBare4(f, a, b, c, d) { return f(a, b, c, d); }
function callBare6(f, a, b, c, d, e, g) { return f(a, b, c, d, e, g); }
function callMethod1(obj, x) { return obj.fn(x); }
function callMonoArrow(x) { return g1.a1(x); }
function callMonoArrowViaObj(o, x) { return o.a1(x); }

// Warm monomorphic arrow sites first, then exercise method-receiver override.
repeat((i) => {
  check(callMonoArrow(i) === 'A:' + (10 + i), 'mono bare arrow');
  check(callMonoArrowViaObj(g1, i) === 'A:' + (10 + i), 'mono method arrow');
  const fake = { tag: 'WRONG', base: -999, fn: g1.a1 };
  check(callMethod1(fake, i) === 'A:' + (10 + i), 'arrow ignores call-site receiver');
  check(callBare0(g1.a0) === 'A:10', 'trampoline arity 0');
  check(callBare1(g1.a1, i) === 'A:' + (10 + i), 'trampoline arity 1');
  check(callBare2(g1.a2, i, 2) === 'A:' + (10 + i * 2), 'trampoline arity 2');
  check(callBare3(g1.a3, i, 1, 2) === 'A:' + (13 + i), 'trampoline arity 3');
  check(callBare4(g1.a4, 1, 2, 3, i) === 'A:' + (16 + i), 'trampoline arity 4');
  check(callBare6(g1.a6, 1, 2, 3, 4, 5, i) === 'A:' + (25 + i), 'trampoline arity 6');
});

// Switch closures at the warm sites: different lexical `this` & different code.
const plainReceiver = {
  tag: 'P',
  base: 500,
  a1(x) { return this.tag + ':' + (this.base + x); },
};
repeat((i) => {
  check(callMonoArrowViaObj(g2, i) === 'B:' + (100 + i), 'second closure same arrow code');
  check(callMonoArrowViaObj(plainReceiver, i) === 'P:' + (500 + i), 'fallback from arrow to plain method');
  check(callBare1(g2.a1, i) === 'B:' + (100 + i), 'second closure via bare trampoline');
}, 400);

// 2. Lexical `arguments` captured by arrow inside non-arrow function.
function captureArguments() {
  const outerThis = this;
  return (idx) => outerThis.label + ':' + arguments.length + ':' + arguments[idx];
}
const argArrow1 = captureArguments.call({ label: 'L1' }, 'p0', 'p1', 'p2');
const argArrow2 = captureArguments.call({ label: 'L2' }, 'q0', 'q1');
function readLexicalArgs(fn, idx) { return fn(idx); }
repeat((i) => {
  check(readLexicalArgs(argArrow1, i % 3) === 'L1:3:p' + (i % 3), 'lexical arguments 1');
  check(readLexicalArgs(argArrow2, i % 2) === 'L2:2:q' + (i % 2), 'lexical arguments 2');
});

// 3. Strict vs sloppy callers & callees (including AGNOSTIC vs context-sensitive).
const frozen = Object.freeze({ v: 1 });
const strictArrowWrite = (() => {
  'use strict';
  return (o) => { o.v = 9; return o.v; };
})();
const sloppyArrowWrite = (o) => { o.v = 9; return o.v; };
const strictAgnosticArrow = (() => {
  'use strict';
  return (s) => s === 'div' || s === 'span' || (s !== null && typeof s === 'object');
})();
const sloppyAgnosticArrow = (s) => s === 'div' || s === 'span';

function sloppyCaller(fn, x) {
  const r = fn(x);
  frozen.v = 2; // must stay sloppy (no throw)
  return r;
}
function strictCaller(fn, x) {
  'use strict';
  const r = fn(x);
  let threw = false;
  try { frozen.v = 2; } catch (e) { threw = e instanceof TypeError; }
  check(threw, 'strict caller strictness preserved');
  return r;
}
repeat((i) => {
  check(sloppyCaller(sloppyArrowWrite, frozen) === 1, 'sloppy -> sloppy arrow');
  check(throwsType(() => sloppyCaller(strictArrowWrite, frozen)), 'sloppy -> strict arrow throws');
  check(strictCaller(sloppyArrowWrite, frozen) === 1, 'strict -> sloppy arrow restores strict');
  check(throwsType(() => strictCaller(strictArrowWrite, frozen)), 'strict -> strict arrow throws');
  check(sloppyCaller(strictAgnosticArrow, (i & 1) ? 'div' : 'p') === ((i & 1) === 1), 'sloppy -> strict agnostic arrow');
  check(strictCaller(sloppyAgnosticArrow, (i & 1) ? 'span' : 'p') === ((i & 1) === 1), 'strict -> sloppy agnostic arrow');
});

// 4. Polymorphic fallback at warm arrow sites: Proxy, bound function, class, new arrow, non-callables.
const proxied = new Proxy(g1.a1, {
  apply(target, thisArg, args) {
    return 'PROXY:' + target.apply(thisArg, args);
  },
});
function addThis(x) { return this.k + x; }
const boundFn = addThis.bind({ k: 40 });
class Ctor { constructor(x) { this.x = x; } }

function invokePoly(fn, x) { return fn(x); }
// First train as monomorphic arrow
repeat((i) => check(invokePoly(g1.a1, i) === 'A:' + (10 + i), 'train mono arrow'));
// Then hit every non-arrow / exotic fallback
check(invokePoly(proxied, 5) === 'PROXY:A:15', 'proxy fallback');
check(invokePoly(boundFn, 2) === 42, 'bound function fallback');
check(throwsType(() => invokePoly(Ctor, 1)), 'class without new throws');
check(throwsType(() => new g1.a1(1)), 'new arrow throws TypeError');
check(new Ctor(7).x === 7, 'class construct ok');
for (const bad of [null, undefined, 0, 42, 'fn', {}, Symbol('s')]) {
  check(throwsType(() => invokePoly(bad, 1)), 'non-callable throws');
}
// Warm site still works for original arrow after fallbacks
check(invokePoly(g1.a1, 7) === 'A:17', 'original arrow still hits after fallback');

// 5. Bimorphic arrow + plain function dispatch.
function bimorphic(fn, x) { return fn(x); }
const dblArrow = (x) => x * 2;
function incPlain(x) { return x + 1; }
repeat((i) => {
  const fn = (i & 1) ? dblArrow : incPlain;
  check(bimorphic(fn, i) === ((i & 1) ? i * 2 : i + 1), 'bimorphic arrow+plain');
});
check(bimorphic(g2.a1, 5) === 'B:105', 'bimorphic third target fallback');
check(bimorphic(proxied, 3) === 'PROXY:A:13', 'bimorphic proxy fallback');

// 6. Recursive calls, pure LEAF predicates, and stack-overflow RangeError recovery.
const isLeafMatch = (x) => x === 'ok' || x === 'yes';
const leafNullish = (x) => x == null;
const leafIsObj = (x) => x !== null && typeof x === 'object';
repeat((i) => {
  check(isLeafMatch((i & 1) ? 'ok' : 'no') === ((i & 1) === 1), 'pure leaf literal eq');
  check(leafNullish((i & 1) ? null : i) === ((i & 1) === 1), 'pure leaf nullish');
  check(leafIsObj((i & 1) ? frozen : 'str') === ((i & 1) === 1), 'pure leaf typeof object');
});

let depth = 0;
const diveArrow = (n) => {
  depth++;
  return callBare1(diveArrow, n + 1) + 1;
};
for (let round = 0; round < 3; round++) {
  depth = 0;
  let caught = null;
  try {
    diveArrow(0);
  } catch (e) {
    caught = e;
  }
  check(caught instanceof RangeError && depth > 50, 'arrow recursion hits RangeError');
  check(callBare1(g1.a1, 3) === 'A:13', 'budget recovered after arrow RangeError');
}

// Self tail call (`fs_is_same_code` streamlined guard) in strict mode.
const tailSum = (() => {
  'use strict';
  return function sum(n, acc) {
    if (n <= 0) return acc;
    return sum(n - 1, acc + n);
  };
})();
check(tailSum(500, 0) === 125250, 'strict self tail call');

console.log('cross-unit arrow calls ok');
