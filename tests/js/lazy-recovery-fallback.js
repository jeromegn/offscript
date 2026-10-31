function check(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + actual + ' !== ' + expected);
}
// These functions must remain eager when their syntax needs outer translation
// state; unrelated supported ordinary functions can still be deferred.
function supported(value) { return value + 1; }
function throughWith(object) { with (object) { return value; } }
check(supported(4), 5, 'supported neighbor');
check(throughWith({ value: 6 }), 6, 'with fallback');
class Base { value() { return 7; } }
class Derived extends Base {
  #secret = 3;
  value() { return super.value() + this.#secret; }
  readSecret() { return this.#secret; }
}
var derived = new Derived();
check(derived.value(), 10, 'super/private fallback');
check(derived.readSecret(), 3, 'private-name fallback');
function* generatorFallback() { yield 1; yield 2; }
check(Array.from(generatorFallback()).join(), '1,2', 'generator fallback');
async function asyncFallback() { return await 8; }
asyncFallback().then(function (value) { check(value, 8, 'async fallback'); });
function makeNewTargetArrow() { return (() => new.target)(); }
check(makeNewTargetArrow(), undefined, 'lexical new.target arrow fallback');
check(new makeNewTargetArrow() === makeNewTargetArrow, true, 'constructed lexical new.target');

// The existing whole-module JS runner has no dynamic compiler. The explicit
// eager/lazy unit matrix prefixes this fixture with lazyRecoveryDynamic=true.
function directEvalFallback() {
  let local = 4;
  var read = eval('(function () { return ++local; })');
  return read() + read();
}
function callsEvalFallback() { return directEvalFallback(); }
if (typeof lazyRecoveryDynamic !== 'undefined' && lazyRecoveryDynamic) {
  check(callsEvalFallback(), 11, 'deferred caller of eager direct eval');
  globalThis.lazyRecoveryEvalGlobal = 9;
  var globalRead = (0, eval)('(function () { return lazyRecoveryEvalGlobal; })');
  check(globalRead(), 9, 'indirect eval global');
  globalThis.lazyRecoveryEvalGlobal = 12;
  check(globalRead(), 12, 'indirect eval observes mutation');
  check(new Function('value', 'return value + lazyRecoveryEvalGlobal;')(3), 15, 'Function fallback');
  delete globalThis.lazyRecoveryEvalGlobal;
}
print('lazy recovery fallback ok');
