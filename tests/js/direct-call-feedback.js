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

// Each target enters twice, and gets hot from backedges on the second entry.
// It has not requested its own native batch when the caller later requests
// one: the caller's quiet entries leave the recorded sites untouched.
function dcPullFactory(seed) {
  return function dcPullTarget(x) {
    var sum = 0;
    for (var i = 0; i < 600; i++) sum += i & 1;
    return seed + x + sum;
  };
}
function dcPullCaller(o, work) {
  var result = 0;
  if (work) for (var i = 0; i < 1200; i++) {
    if (i === 0 || i === 950) result += o.run(3);
  }
  return result;
}
var dcPullOld = dcPullFactory(10), dcPullObject = {run: dcPullOld};
dcAssert(dcPullCaller(dcPullObject, true) === 626, 'pull target heat');
for (var dcI = 0; dcI < 12000; dcI++) dcAssert(dcPullCaller(dcPullObject, false) === 0, 'pull caller heat');
dcAssert(dcPullCaller(dcPullObject, true) === 626, 'backedge-hot callee after caller tier-up');
dcPullObject.run = dcPullFactory(30);
dcAssert(dcPullCaller(dcPullObject, true) === 666, 'backedge-hot closure live scope');
dcPullObject.run = dcMinus; dcPullOld = null;
if (typeof JAWSM === 'object') JAWSM.collectGarbage();
else if (typeof gc === 'function') gc();
dcAssert(dcPullCaller(dcPullObject, true) === 4, 'callee replacement after GC');
// A cold target is not eligible merely because its caller is hot.
function dcPullCold(x) { return x + 20; }
function dcPullColdCaller(o, work) {
  var result = 0;
  if (work) for (var i = 0; i < 1200; i++) {
    if (i === 0 || i === 950) result += o.run(3);
  }
  return result;
}
var dcPullColdObject = {run: dcPullCold};
dcAssert(dcPullColdCaller(dcPullColdObject, true) === 46, 'cold target first calls');
for (var dcI = 0; dcI < 12000; dcI++) dcPullColdCaller(dcPullColdObject, false);
dcAssert(dcPullColdCaller(dcPullColdObject, true) === 46, 'cold target generic call');
dcPullColdObject.run = dcPlus;
dcAssert(dcPullColdCaller(dcPullColdObject, true) === 8, 'cold target changes');
console.log('backedge-hot callee scope, GC and cold calls ok');

// Feedback for arrows must use the receiver and scope of the live closure.
function dcArrowCapture(seed) {
  this.arrow = x => [this.seed, arguments[0], new.target, x];
  this.seed = seed;
}
function dcArrowAll(f, x) { return f(x); }
var dcArrowCaptureA = new dcArrowCapture(17), dcArrowCaptureB = new dcArrowCapture(29);
for (var dcI = 0; dcI < 12000; dcI++) dcAssert(dcArrowAll(dcArrowCaptureA.arrow, 3)[0] === 17, 'arrow warm receiver');
var dcArrowValues = dcArrowAll(dcArrowCaptureB.arrow, 4);
dcAssert(dcArrowValues[0] === 29 && dcArrowValues[1] === 29 && dcArrowValues[2] === dcArrowCapture && dcArrowValues[3] === 4, 'arrow live receiver arguments and new.target');
function dcArrowLexical(seed) { return x => seed + x; }
var dcArrowLexicalA = dcArrowLexical(7), dcArrowLexicalB = dcArrowLexical(31);
function dcArrowCallback(f, x) { return f(x); }
for (var dcI = 0; dcI < 12000; dcI++) dcAssert(dcArrowCallback(dcArrowLexicalA, 2) === 9, 'arrow callback warm');
dcAssert(dcArrowCallback(dcArrowLexicalB, 2) === 33 && dcArrowCallback(dcArrowLexicalB, 3) === 34, 'arrow same code different scope');
dcAssert([1, 2].map(dcArrowLexicalB).join(',') === '32,33', 'builtin arrow callback');
dcAssert(dcArrowCallback(dcMinus, 2) === 1, 'arrow replaced by ordinary function');
var dcArrowMethodA = {seed: 51, make: function () { return x => this.seed + x; }};
var dcArrowMethodB = {seed: 73, make: dcArrowMethodA.make};
function dcArrowMethodCall(o, x) { return o.run(x); }
var dcArrowMethodHolder = {run: dcArrowMethodA.make()};
for (var dcI = 0; dcI < 12000; dcI++) dcAssert(dcArrowMethodCall(dcArrowMethodHolder, 1) === 52, 'arrow method warm');
dcArrowMethodHolder.run = dcArrowMethodB.make();
dcAssert(dcArrowMethodCall(dcArrowMethodHolder, 1) === 74 && dcArrowMethodCall(dcArrowMethodHolder, 2) === 75, 'arrow method lexical this');
dcArrowMethodHolder.run = dcMinus;
dcAssert(dcArrowMethodCall(dcArrowMethodHolder, 5) === 4, 'arrow method replacement');
console.log('arrow live scope, lexical context and callbacks ok');

// Guarded new preserves the frontend's live prototype and constructor result.
function dcNewFunction(x) { this.value = x; this.target = new.target; }
function dcNewAt(C, x) { return new C(x); }
for (var dcI = 0; dcI < 12000; dcI++) dcAssert(dcNewAt(dcNewFunction, dcI).target === dcNewFunction, 'function construct warm');
var dcNewPrototype = {changed: true}; dcNewFunction.prototype = dcNewPrototype;
var dcNewObject = dcNewAt(dcNewFunction, 8);
dcAssert(Object.getPrototypeOf(dcNewObject) === dcNewPrototype && dcNewObject.value === 8, 'new reads changed prototype');
class DcNewBase { field = 11; constructor(x) { this.value = x; this.target = new.target; } }
class DcNewDerived extends DcNewBase { derived = 13; constructor(x) { super(x + 1); this.total = this.field + this.derived; } }
function dcNewBaseAt(C, x) { return new C(x); }
function dcNewDerivedAt(C, x) { return new C(x); }
for (var dcI = 0; dcI < 12000; dcI++) {
  dcAssert(dcNewBaseAt(DcNewBase, 3).field === 11, 'base fields warm');
  dcAssert(dcNewDerivedAt(DcNewDerived, 3).total === 24, 'derived fields warm');
}
var dcNewDerivedObject = dcNewDerivedAt(DcNewDerived, 9);
dcAssert(dcNewDerivedObject.target === DcNewDerived && dcNewDerivedObject.value === 10 && dcNewDerivedObject instanceof DcNewBase, 'derived new.target and this');
function dcNewReturns(x) { if (x < 0) throw new TypeError('construct throw'); return {answer: x + 9}; }
function dcNewReturnAt(C, x) { return new C(x); }
for (var dcI = 0; dcI < 12000; dcI++) dcAssert(dcNewReturnAt(dcNewReturns, 2).answer === 11, 'return object warm');
dcCaught = false;
try { dcNewReturnAt(dcNewReturns, -1); } catch (e) { dcCaught = e instanceof TypeError && e.message === 'construct throw'; }
dcAssert(dcCaught && dcNewReturnAt(dcNewReturns, 4).answer === 13, 'constructor throw restores state');
function DcAlternateTarget() {}
DcAlternateTarget.prototype = {alternate: true};
var dcReflected = Reflect.construct(dcNewFunction, [37], DcAlternateTarget);
dcAssert(dcReflected.target === DcAlternateTarget && dcReflected.value === 37 && Object.getPrototypeOf(dcReflected) === DcAlternateTarget.prototype, 'Reflect.construct stays generic');
class DcBuiltinSubclass extends Array { constructor(x) { super(x); this.extra = 1; } }
function dcNewBuiltinAt(C, x) { return new C(x); }
for (var dcI = 0; dcI < 12000; dcI++) dcAssert(dcNewBuiltinAt(DcBuiltinSubclass, 2).length === 2, 'builtin subclass generic');
dcAssert(dcNewBuiltinAt(DcBuiltinSubclass, 3).extra === 1, 'builtin subclass fields');
console.log('construct prototypes, fields, derived this, new.target and exceptions ok');

// This constructor needs both an escaping vector and current_function.
function DcVectorConstructor() {
  this.values = arguments;
  this.callee = arguments.callee;
  this.target = new.target;
  if (arguments[0] < 0) throw new RangeError('vector constructor');
}
function dcVectorNewAt(C, x) { return new C(x); }
for (var dcI = 0; dcI < 12000; dcI++) {
  var dcVectorObject = dcVectorNewAt(DcVectorConstructor, dcI);
  dcAssert(dcVectorObject.callee === DcVectorConstructor && dcVectorObject.values[0] === dcI, 'vector constructor protocol warm');
}
dcCaught = false;
try { dcVectorNewAt(DcVectorConstructor, -1); } catch (e) { dcCaught = e instanceof RangeError && e.message === 'vector constructor'; }
dcAssert(dcCaught && dcVectorNewAt(DcVectorConstructor, 21).target === DcVectorConstructor, 'vector constructor exception restores protocol');
class DcVectorDerived extends DcVectorConstructor { constructor(x) { super(x + 1); this.derived = 1; } }
function dcVectorDerivedNew(C, x) { return new C(x); }
for (var dcI = 0; dcI < 12000; dcI++) {
  var dcVectorDerivedObject = dcVectorDerivedNew(DcVectorDerived, 3);
  dcAssert(dcVectorDerivedObject.values[0] === 4 && dcVectorDerivedObject.target === DcVectorDerived && dcVectorDerivedObject.derived === 1, 'vector derived protocol and super');
}
dcAssert(new DcVectorConstructor(1, 2, 3, 4, 5, 6, 7).values.length === 7, 'vector wide entry');
console.log('vector constructors preserve arguments, callee, budget and super');

function dcVectorFactory(seed) { return function DcScopedVector() { this.seed = seed; this.self = arguments.callee; }; }
function dcScopedVectorNew(C) { return new C(); }
var dcScopedVectorA = dcVectorFactory(41), dcScopedVectorB = dcVectorFactory(59);
for (var dcI = 0; dcI < 12000; dcI++) dcAssert(dcScopedVectorNew(dcScopedVectorA).seed === 41, 'constructor scope warm');
dcAssert(dcScopedVectorNew(dcScopedVectorB).seed === 59 && dcScopedVectorNew(dcScopedVectorB).self === dcScopedVectorB, 'constructor live closure scope');
dcScopedVectorA = null;
if (typeof JAWSM === 'object') JAWSM.collectGarbage();
function DcReplacementVector() { this.replaced = true; }
dcAssert(dcScopedVectorNew(DcReplacementVector).replaced, 'constructor replaced after GC');
var dcConstructDepth = 0;
function DcConstructBudget(n) { this.self = arguments.callee; dcConstructDepth++; if (n) new DcConstructBudget(n - 1); }
function dcConstructBudgetAt(C, n) { return new C(n); }
for (var dcI = 0; dcI < 12000; dcI++) dcConstructBudgetAt(DcConstructBudget, 3);
dcConstructDepth = 0; dcCaught = false;
try { dcConstructBudgetAt(DcConstructBudget, 100000); } catch (e) { dcCaught = e instanceof RangeError; }
dcAssert(dcCaught && dcConstructDepth > 50 && dcConstructDepth < 30000, 'constructor call budget');
dcAssert(dcConstructBudgetAt(DcConstructBudget, 2).self === DcConstructBudget, 'constructor budget restored');
console.log('constructor live scope, replacement, GC and call budget ok');

// Forwarding vector adapters must not add a second constructor stack frame.
function DcConstructStack(fail) { this.self = arguments.callee; if (fail) throw new Error('constructor stack'); }
function dcConstructStackCall(C, fail) { return new C(fail); }
for (var dcI = 0; dcI < 12000; dcI++) dcConstructStackCall(DcConstructStack, false);
try { dcConstructStackCall(DcConstructStack, true); } catch (e) {
  console.log(e.stack.split('\n').slice(1, 3).map(function (s) {
    var m = /\b(DcConstructStack|dcConstructStackCall) \(.*:(\d+):(\d+)\)/.exec(s);
    return m ? m[1] + '@' + m[2] + ':' + m[3] : 'missing';
  }).join(' '));
}
