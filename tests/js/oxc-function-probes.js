// Also run with FERROSCRIPT_PROBE_FUNCTIONS to exercise first-call probes.
function outer(globalThis, print) {
  function captured() { return 41; }
  return () => captured() + 1;
}
const closure = outer(globalThis, print);
print(closure() + ' ' + closure());
function strict() { 'use strict'; return this === undefined; }
print(strict());
const object = {
  n: 3,
  method(x) { return this.n + x; },
  get value() { return this.n; },
  set value(n) { this.n = n; },
  *values() { yield this.n; }
};
object.value = 4;
print(object.method(2) + ' ' + object.value + ' ' + object.values().next().value);
class Base { value() { return 5; } }
class Derived extends Base {
  #n = 6;
  constructor() { super(); }
  value() { return super.value() + this.#n; }
}
print(new Derived().value());
const expression = () => ({ value: 7 });
const nested = () => () => 8;
print(expression().value + ' ' + nested()());
function reflection() { return 9; }
print(reflection.toString() === 'function reflection() { return 9; }' &&
  expression.toString() === '() => ({ value: 7 })' && nested.toString() === '() => () => 8');
async function asynchronous() { return 10; }
asynchronous().then(x => print(x));
const asyncArrow = async () => 11;
asyncArrow().then(x => print(x));
// An astral character checks scalar columns in the probe table.
const unicode = '😀'; function afterUnicode() { return unicode.length; }
print(afterUnicode());
