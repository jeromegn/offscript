function inheritedCheck(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + actual + ' !== ' + expected);
}
function inheritedTarget(value) { return value + 1; }
function inheritedCaller(value) { return inheritedTarget(value); }
function inheritedSloppy() { return this; }
function inheritedStrict() { 'use strict'; return this; }
function inheritedReceivers() { return inheritedSloppy() === globalThis && inheritedStrict() === undefined; }
function inheritedThrows(value) { if (value) throw value; return 42; }
function inheritedCatch(value) { try { return inheritedThrows(value); } catch (error) { return error; } }
var inheritedOriginal = inheritedTarget;
inheritedCheck(inheritedCaller(1), 2, 'first batch/callee call');
inheritedCheck(inheritedCaller(2), 3, 'installed same-batch direct target');
inheritedCheck(inheritedReceivers(), true, 'strict and sloppy receivers');
var inheritedMarker = {};
inheritedCheck(inheritedCatch(inheritedMarker), inheritedMarker, 'exception identity');
inheritedCheck(inheritedCatch(null), 42, 'budget and protocol restoration');
inheritedTarget = function (value) { return value * 2; };
inheritedCheck(inheritedCaller(3), 6, 'replacement function');
globalThis.inheritedTarget = function () { 'use strict'; return this; };
inheritedCheck(inheritedCaller(3), undefined, 'replacement strict protocol');
inheritedTarget = inheritedOriginal.bind(null, 7);
inheritedCheck(inheritedCaller(3), 8, 'bound replacement');
inheritedTarget = new Proxy(inheritedOriginal, { apply(target, receiver, args) { return args[0] + 20; } });
inheritedCheck(inheritedCaller(3), 23, 'proxy replacement');
inheritedTarget = 17;
var inheritedNotCallable = false;
try { inheritedCaller(3); } catch (error) { inheritedNotCallable = error instanceof TypeError; }
inheritedCheck(inheritedNotCallable, true, 'non-callable replacement');
inheritedTarget = inheritedOriginal;
inheritedCheck(inheritedCaller(4), 5, 'restored original');
// The callee value must be read before argument effects, including rebinding.
function inheritedArguments() { return inheritedTarget((inheritedTarget = function () { return 99; }, 5)); }
inheritedCheck(inheritedArguments(), 6, 'callee read before argument effects');
inheritedCheck(inheritedCaller(1), 99, 'subsequent call sees rebound target');
inheritedTarget = inheritedOriginal;
// One scalar body, two Function values with different captured environments.
function makeAccessorTarget(captured) {
  function accessorTarget(value) { return captured + value; }
  return accessorTarget;
}
function callAccessorTarget(value) { return accessorTarget(value); }
var accessorFirst = makeAccessorTarget(10), accessorSecond = makeAccessorTarget(20);
globalThis.accessorTarget = accessorFirst;
inheritedCheck(callAccessorTarget(1), 11, 'first captured scope');
globalThis.accessorTarget = accessorSecond;
inheritedCheck(callAccessorTarget(1), 21, 'same code with second captured scope');
var accessorGets = 0;
Object.defineProperty(globalThis, 'accessorTarget', {
  configurable: true,
  get: function () {
    accessorGets++;
    Object.defineProperty(globalThis, 'accessorTarget', { value: accessorSecond, writable: true, configurable: true });
    return accessorFirst;
  }
});
inheritedCheck(callAccessorTarget(2), 12, 'getter result scope survives rebinding');
inheritedCheck(accessorGets, 1, 'callee getter runs once');
inheritedCheck(callAccessorTarget(2), 22, 'next call sees getter replacement');
// A unit's own call graph must still honor imported runtime functions that
// reenter JavaScript and observe the current receiver/argument protocol.
function importedStrictReceiver() { 'use strict'; return this; }
function importedReflectCall(receiver) { return Reflect.apply(importedStrictReceiver, receiver, [1, 2]); }
function importedArrayCall(receiver) { return [1, 2].map(importedStrictReceiver, receiver)[1]; }
function importedApplyCall(receiver) { return importedStrictReceiver.apply(receiver, []); }
var importedReceiver = { label: 'unit receiver' };
for (var importedIteration = 0; importedIteration < 3; importedIteration++) {
  inheritedCheck(importedReflectCall(importedReceiver), importedReceiver, 'Reflect.apply receiver through import');
  inheritedCheck(importedArrayCall(importedReceiver), importedReceiver, 'Array.map receiver through import');
  inheritedCheck(importedApplyCall(undefined), undefined, 'Function.apply strict undefined through import');
  inheritedCheck(inheritedReceivers(), true, 'receiver protocol restored after imports');
}
print('inherited direct calls ok');
