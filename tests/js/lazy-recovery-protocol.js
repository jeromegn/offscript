function check(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + actual + ' !== ' + expected);
}
var attempts = 0, marker = {};
function firstCallThrows(value) {
  attempts++;
  if (attempts === 1) throw marker;
  return value + attempts;
}
var saved = firstCallThrows;
try { saved(1); throw new Error('first call must throw'); }
catch (error) { check(error === marker, true, 'first throw identity'); }
check(saved(10), 12, 'second call executes body once');
check(firstCallThrows(10), 13, 'third call shares original function');
check(saved === firstCallThrows, true, 'throwing call preserves identity');

function factorial(n) { return n < 2 ? 1 : n * factorial(n - 1); }
function even(n) { return n === 0 || odd(n - 1); }
function odd(n) { return n !== 0 && even(n - 1); }
check(factorial(8), 40320, 'first recursive call');
check(factorial(6), 720, 'healed recursion');
check(even(20) && !odd(20), true, 'mutual recursion');
function recurseForever(n) { return 1 + recurseForever(n + 1); }
for (var round = 0; round < 2; round++) {
  var depthError = false;
  try { recurseForever(0); } catch (error) { depthError = error instanceof RangeError; }
  check(depthError, true, 'cold and healed call-depth guard');
  check(factorial(4), 24, 'call budget restored after overflow');
}

function strictReceiver() { 'use strict'; return this; }
function sloppyReceiver() { return this === globalThis; }
check(strictReceiver(), undefined, 'strict cold receiver');
check(sloppyReceiver(), true, 'sloppy cold receiver');
check(strictReceiver.call(marker), marker, 'strict healed receiver');
check(sloppyReceiver(), true, 'strictness restored after nested calls');
function mappedArgument(value) { arguments[0] += 2; return value; }
check(mappedArgument(3), 5, 'cold mapped arguments');
check(mappedArgument(8), 10, 'healed mapped arguments');
function DeferredConstructor(value) { this.value = value; this.correctTarget = new.target === DeferredConstructor; }
var prototype = DeferredConstructor.prototype;
var first = new DeferredConstructor(7), second = new DeferredConstructor(9);
check(first.value + second.value, 16, 'cold and healed constructors');
check(first.correctTarget && second.correctTarget, true, 'new.target preserved');
check(Object.getPrototypeOf(first) === prototype && Object.getPrototypeOf(second) === prototype, true, 'constructor prototype');
print('lazy recovery protocol ok');
