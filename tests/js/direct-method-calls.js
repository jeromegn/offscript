function methodCheck(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + actual + ' !== ' + expected);
}
class DirectMethod {
  constructor(value) { this.value = value; }
  directRead(value) { return this.value + value; }
  directSelf() { return this; }
  directThrow(value) { if (value) throw value; return 19; }
  static directStatic() { return this; }
}
function methodRead(receiver, value) { 'use strict'; return receiver.directRead(value); }
function methodSelf(receiver) { 'use strict'; return receiver.directSelf(); }
function methodStatic(receiver) { 'use strict'; return receiver.directStatic(); }
function methodCatch(receiver, value) { 'use strict'; try { return receiver.directThrow(value); } catch (error) { return error; } }
var methodFirst = new DirectMethod(10), methodSecond = new DirectMethod(20), methodToken = {};
for (var methodIteration = 0; methodIteration < 5; methodIteration++) {
  methodCheck(methodRead(methodFirst, 2), 12, 'first receiver');
  methodCheck(methodRead(methodSecond, 3), 23, 'second receiver');
  methodCheck(methodSelf(methodFirst), methodFirst, 'receiver identity');
  methodCheck(methodStatic(DirectMethod), DirectMethod, 'static receiver');
  methodCheck(methodCatch(methodFirst, methodToken), methodToken, 'exception identity');
  methodCheck(methodCatch(methodFirst, null), 19, 'budget restored');
}
var methodOriginal = methodFirst.directRead;
methodFirst.directRead = function (value) { return value + arguments.length; };
methodCheck(methodRead(methodFirst, 7), 8, 'arguments-observing replacement');
methodFirst.directRead = methodOriginal.bind(methodSecond, 5);
methodCheck(methodRead(methodFirst, 7), 25, 'bound replacement');
methodFirst.directRead = new Proxy(methodOriginal, { apply: function (target, receiver, args) { return args[0] + 30; } });
methodCheck(methodRead(methodFirst, 7), 37, 'proxy replacement');
methodFirst.directRead = null;
var methodThrew = false;
try { methodRead(methodFirst, 7); } catch (error) { methodThrew = error instanceof TypeError; }
methodCheck(methodThrew, true, 'non-callable replacement');
var methodGets = 0;
Object.defineProperty(methodFirst, 'directRead', { configurable: true, get: function () {
  methodGets++;
  Object.defineProperty(methodFirst, 'directRead', { value: function () { return 99; }, writable: true, configurable: true });
  return methodOriginal;
} });
methodCheck(methodRead(methodFirst, 2), 12, 'getter callee snapshot');
methodCheck(methodGets, 1, 'getter read once');
methodCheck(methodRead(methodFirst, 2), 99, 'next call sees replacement');
var methodProxy = new Proxy(methodSecond, { get: function (target, key, receiver) {
  if (key === 'value') return 40;
  return Reflect.get(target, key, receiver);
} });
methodCheck(methodRead(methodProxy, 2), 42, 'proxy receiver remains visible');
function makeCapturedMethod(value) { return new (class { capturedRead() { return value; } }); }
function readCapturedMethod(receiver) { return receiver.capturedRead(); }
methodCheck(readCapturedMethod(makeCapturedMethod(31)), 31, 'first closure environment');
methodCheck(readCapturedMethod(makeCapturedMethod(41)), 41, 'same code second environment');
function directPrimitiveSelf() { return this; }
Number.prototype.directPrimitiveSelf = directPrimitiveSelf;
function primitiveMethodCall(value) { return value.directPrimitiveSelf(); }
methodCheck(primitiveMethodCall(7).valueOf(), 7, 'sloppy primitive receiver');
delete Number.prototype.directPrimitiveSelf;
var methodArrow = (function () { return () => this; }).call(methodToken);
methodSecond.directSelf = methodArrow;
methodCheck(methodSelf(methodSecond), methodToken, 'arrow receiver fallback');
print('direct method calls ok');
