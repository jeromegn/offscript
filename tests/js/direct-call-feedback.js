// Run as native, interpreter-only, and low-threshold deterministic tier-up.
// Dynamic callee locals force feedback, rather than static name resolution.
function dcAssert(value, label) { if (!value) throw new Error(label); }
function dcPlus(x) { return x + 1; }
function dcMinus(x) { return x - 1; }
function dcInvoke(f, x) { return f(x); }
function dcMethod(o, x) { return o.run(x); }
function dcFactory(seed) { return function dcClosure(x) { return seed + x; }; }
var dcObject = {run: dcPlus}, dcSum = 0;
for (var dcI = 0; dcI < 12000; dcI++) dcSum += dcInvoke(dcPlus, dcI) + dcMethod(dcObject, dcI);
dcAssert(dcSum === 144012000, 'warm calls');
// The live callee was read before the argument reassigned its binding.
var dcVariable = dcPlus;
function dcVariableOrder() { return dcVariable((dcVariable = dcMinus, 10)); }
function dcMethodOrder(o) { return o.run((o.run = dcMinus, 10)); }
for (var dcI = 0; dcI < 6000; dcI++) {
  dcVariable = dcPlus; dcAssert(dcVariableOrder() === 11, 'variable argument order');
  dcObject.run = dcPlus; dcAssert(dcMethodOrder(dcObject) === 11, 'method argument order');
}
dcAssert(dcVariableOrder() === 9 && dcMethodOrder(dcObject) === 9, 'guard tests captured callee');
// A fresh closure of identical code must use its own captured scope.
var dcOld = dcFactory(10), dcFresh = dcFactory(50);
function dcClosureInvoke(f, x) { return f(x); }
for (var dcI = 0; dcI < 6000; dcI++) dcAssert(dcClosureInvoke(dcOld, 2) === 12, 'old closure');
dcAssert(dcClosureInvoke(dcFresh, 2) === 52 && dcClosureInvoke(dcOld, 2) === 12, 'live closure scope');
// Drop the only closure reference, collect, then miss the compiled guard.
var dcDead = dcFactory(100), dcHolder = {run: dcDead};
function dcChange(o, x) { return o.run(x); }
for (var dcI = 0; dcI < 6000; dcI++) dcAssert(dcChange(dcHolder, 1) === 101, 'mono before GC');
dcHolder.run = dcMinus; dcDead = null;
if (typeof JAWSM === 'object') JAWSM.collectGarbage();
else if (typeof gc === 'function') gc();
dcAssert(dcChange(dcHolder, 8) === 7, 'fallback after GC');
console.log('order, closure scope, mutation and GC ok');

function dcReceiver() { return this; }
function dcStrictReceiver() { 'use strict'; return this; }
var dcArrowOwner = {value: 71, make: function () { return x => this.value + x; }};
var dcArrow = dcArrowOwner.make(), dcBound = dcPlus.bind({ignored: true});
function dcSpecial(f, x) { return f(x); }
function dcThisCall(o) { return o.run(); }
function dcBare(f) { return f(); }
for (var dcI = 0; dcI < 6000; dcI++) dcAssert(dcBare(dcReceiver) === globalThis, 'sloppy guarded bare call');
for (var dcI = 0; dcI < 6000; dcI++) dcAssert(dcSpecial(dcPlus, 1) === 2, 'special warm');
dcAssert(dcSpecial(dcBound, 4) === 5 && dcSpecial(dcArrow, 4) === 75, 'bound/arrow');
dcAssert(dcThisCall({run: dcReceiver}) !== globalThis, 'object this');
dcAssert(dcReceiver.call(null) === globalThis && typeof dcReceiver.call(3) === 'object', 'sloppy this coercion');
dcAssert(dcStrictReceiver.call(3) === 3 && dcStrictReceiver.call(null) === null, 'strict this');
function dcDefault(x = 9) { return x + 1; }
function dcRest(x, ...rest) { return x + rest.length + rest[1]; }
function dcArguments(x) { arguments[0] = x + 2; return x + arguments.length; }
dcAssert(dcSpecial(dcDefault, undefined) === 10, 'default');
dcAssert(dcRest(1, 2, 3) === 6 && dcSpecial(dcArguments, 4) === 7, 'rest/arguments');
var dcGetterReads = 0;
var dcGetter = {get run() { dcGetterReads++; return dcGetterReads % 2 ? dcPlus : dcMinus; }};
dcAssert(dcMethod(dcGetter, 10) === 11 && dcMethod(dcGetter, 10) === 9 && dcGetterReads === 2, 'getter returns functions');
dcAssert(dcPlus.call(null, 5) === 6 && dcMinus.apply(null, [5]) === 4, 'call/apply');
function dcCtor(x) { this.value = x; this.target = new.target; }
function dcOtherCtor(x) { this.value = x + 10; this.target = new.target; }
function dcConstruct(C, x) { return new C(x); }
for (var dcI = 0; dcI < 6000; dcI++) dcAssert(dcConstruct(dcCtor, dcI).target === dcCtor, 'new warm');
var dcMade = dcConstruct(dcOtherCtor, 3);
dcAssert(dcMade.value === 13 && dcMade.target === dcOtherCtor && dcMade instanceof dcOtherCtor, 'new fallback/new.target');
console.log('call protocol variants ok');

function dcThrows(x) { if (x < 0) throw new TypeError('direct throw'); return x; }
function dcException(f, x) { return f(x); }
for (var dcI = 0; dcI < 6000; dcI++) dcAssert(dcException(dcThrows, 1) === 1, 'exception warm');
var dcCaught = false;
try { dcException(dcThrows, -1); } catch (e) { dcCaught = e instanceof TypeError && e.message === 'direct throw'; }
dcAssert(dcCaught && dcException(dcThrows, 2) === 2, 'exception restores budget/context');
function dcStackLeaf(x) { return x ? new Error('direct stack') : null; }
function dcStackMid(o, x) { return o.leaf(x); }
function dcStackTop(o, x) { return o.mid(o, x); }
var dcStackObject = {leaf: dcStackLeaf, mid: dcStackMid};
for (var dcI = 0; dcI < 12000; dcI++) dcStackTop(dcStackObject, 0);
var dcStackLines = dcStackTop(dcStackObject, 1).stack.split('\n').slice(1, 4);
var dcFrames = dcStackLines.map(function (line) {
  var match = /\b(dcStack\w+)(?: \[as \w+\])? \(.*:(\d+):(\d+)\)/.exec(line);
  return match ? match[1] + '@' + match[2] + ':' + match[3] : 'missing';
});
console.log(dcFrames.join(' '));
// The protocol's bounded recursion must survive both successful and throwing calls.
var dcDepth = 0, dcBudgetObject = {run: dcBudget};
function dcBudget(o, n) { dcDepth++; if (n) return 1 + o.run(o, n - 1); return 0; }
for (var dcI = 0; dcI < 1000; dcI++) dcAssert(dcBudget(dcBudgetObject, 8) === 8, 'recursion warm');
dcDepth = 0; dcCaught = false;
try { dcBudget(dcBudgetObject, 100000); } catch (e) { dcCaught = e instanceof RangeError; }
dcAssert(dcCaught && dcDepth > 50 && dcDepth < 30000, 'bounded stack overflow');
dcAssert(dcBudget(dcBudgetObject, 4) === 4, 'budget restored after overflow');
console.log('exceptions, stacks and call budget ok');

function* dcGenerator(x) { yield x + 1; }
async function dcAsync(x) { return x + 2; }
dcAssert(dcSpecial(dcGenerator, 4).next().value === 5, 'generator generic fallback');
dcSpecial(dcAsync, 4).then(function (value) {
  dcAssert(value === 6, 'async generic fallback');
  console.log('generator and async fallback ok');
});

// Constructor source descriptors can anchor at the class. Tier-up already
// names this frame constructor; normalize that name, retaining exact positions.
function dcCtorTrace(x) { return x ? new Error('constructor trace') : null; }
class DcTraceClass { constructor(x) { this.trace = dcCtorTrace(x); } }
function dcNewTrace(C, x) { return new C(x); }
for (var dcI = 0; dcI < 6000; dcI++) dcNewTrace(DcTraceClass, 0);
var dcCtorFrames = dcNewTrace(DcTraceClass, 1).trace.stack.split('\n').slice(1, 3).map(function (line) {
  var match = /\b(dcCtorTrace|DcTraceClass|constructor) \(.*:(\d+):(\d+)\)/.exec(line);
  return match ? (match[1] === 'DcTraceClass' ? 'constructor' : match[1]) + '@' + match[2] + ':' + match[3] : 'missing';
});
console.log(dcCtorFrames.join(' '));

// A coercion callback captures a stack from a small direct callee that
// Cranelift may inline. Compare its frame and caller position with a guard miss.
var dcCoerceSeen;
function dcCoercionValue() { dcCoerceSeen = new Error('coercion'); return 2; }
function dcCoerceSite(f, x) { return f(x); }
function dcAltPlus(x) { return x + 1; }
for (var dcI = 0; dcI < 12000; dcI++) dcCoerceSite(dcPlus, dcI);
function dcCoercionFrames() {
  return dcCoerceSeen.stack.split('\n').slice(1, 4).map(function (line) {
    var m = /\b(dcCoercionValue|dcPlus|dcAltPlus|dcCoerceSite)(?: \[as \w+\])? \(.*:(\d+):(\d+)\)/.exec(line);
    // Runtime operator positions already differ from V8 (error-stack.md).
    // Check the callee frame's identity and the caller's exact call position.
    return m ? (m[1] === 'dcAltPlus' ? 'dcPlus' : m[1]) + (m[1] === 'dcCoerceSite' ? '@' + m[2] + ':' + m[3] : '') : 'missing';
  }).join(' ');
}
var dcPrimitive = {valueOf: dcCoercionValue};
dcAssert(dcCoerceSite(dcPlus, dcPrimitive) === 3, 'direct coercion');
var dcInlineFrames = dcCoercionFrames();
dcAssert(dcCoerceSite(dcAltPlus, dcPrimitive) === 3, 'fallback coercion');
dcAssert(dcInlineFrames === dcCoercionFrames(), 'inlined frame/call position matches fallback');
dcAssert(dcInlineFrames.indexOf('dcCoercionValue dcPlus dcCoerceSite@') === 0, 'inlined callee frame present');
console.log('coercion stack ok');

// Heat the target on its own, then introduce a different caller. With one-byte
// source batches this exercises a scalar entry published by an earlier batch.
function dcEarlierTarget(x) { return x + 101; }
for (var dcI = 0; dcI < 12000; dcI++) dcAssert(dcEarlierTarget(dcI) === dcI + 101, 'earlier target');
function dcLaterCaller(f, x) { return f(x); }
for (var dcI = 0; dcI < 12000; dcI++) dcAssert(dcLaterCaller(dcEarlierTarget, dcI) === dcI + 101, 'earlier batch scalar entry');
// Changing targets after the last heat ticks must not affect correctness.
// The first activation stays interpreted (there is no OSR), closes its window
// at the threshold, and changes its target only afterwards. On the next entry
// the recorded target is stale, so a specialised call must take its fallback.
function dcWindowLoop(o, change) {
  var sum = 0;
  for (var i = 0; i < 1200; i++) {
    if (change && i === 1100) o.run = dcMinus;
    sum += o.run(2);
  }
  return sum;
}
var dcWindowObject = {run: dcPlus};
dcAssert(dcWindowLoop(dcWindowObject, true) === 3400, 'target changes after recording window');
dcAssert(dcWindowLoop(dcWindowObject, false) === 1200, 'closed-window guard fallback');
console.log('earlier batch and closed recording window ok');

// The outside-batch entry takes the closure read at this call, including its
// own scope. Replacement and collection cannot make the stored code index
// retain an old closure or accidentally call it.
function dcPublishedFactory(seed) { return function dcPublishedClosure(x) { return seed + x; }; }
var dcPublishedOld = dcPublishedFactory(200);
for (var dcI = 0; dcI < 12000; dcI++) dcAssert(dcPublishedOld(1) === 201, 'published target warm');
function dcPublishedCaller(o, x) { return o.run(x); }
var dcPublishedObject = {run: dcPublishedOld};
for (var dcI = 0; dcI < 12000; dcI++) dcAssert(dcPublishedCaller(dcPublishedObject, 3) === 203, 'published caller warm');
dcPublishedObject.run = dcPublishedFactory(500);
dcAssert(dcPublishedCaller(dcPublishedObject, 3) === 503, 'published target live scope');
dcPublishedObject.run = function dcPublishedReplacement(x) { return x * 3; };
dcPublishedOld = null;
if (typeof JAWSM === 'object') JAWSM.collectGarbage();
else if (typeof gc === 'function') gc();
for (var dcI = 0; dcI < 12000; dcI++) dcAssert(dcPublishedCaller(dcPublishedObject, 3) === 9, 'published replacement tiers up');
console.log('published closure scope and replaced callee ok');

// Publishing PLAIN is not sufficient to publish a scalar entry: a target
// which needs the original argument vector must keep the ordinary frontend.
// Warm these targets before their callers, including arguments aliasing.
for (var dcI = 0; dcI < 12000; dcI++) {
  dcAssert(dcRest(1, 2, 3) === 6, 'rest target warm');
  dcAssert(dcArguments(4) === 7, 'arguments target warm');
  dcAssert(dcDefault(undefined) === 10, 'default target warm');
}
function dcPublishedRestCaller(f) { return f(1, 2, 3); }
function dcPublishedArgumentsCaller(f) { return f(4); }
function dcPublishedDefaultCaller(f) { return f(undefined); }
for (var dcI = 0; dcI < 12000; dcI++) {
  dcAssert(dcPublishedRestCaller(dcRest) === 6, 'published vector fallback');
  dcAssert(dcPublishedArgumentsCaller(dcArguments) === 7, 'published aliased arguments');
  dcAssert(dcPublishedDefaultCaller(dcDefault) === 10, 'published default parameters');
}
console.log('published defaults and vector argument fallback ok');
