// ClassDefinitionEvaluation checks IsConstructor(superclass) before it reads
// superclass.prototype.
function check(value, label) { if (!value) throw new Error(label); }

var reads = 0;
function observe(target) {
  Object.defineProperty(target, 'prototype', {
    get: function() { reads += 1; return Object.prototype; },
    configurable: true,
  });
  return target;
}

[
  observe(Math.max),
  observe(({ method() {} }).method),
  observe(() => {}),
  observe(async function() {}),
  5,
  undefined,
].forEach(function(heritage, index) {
  var threw = false;
  try { class C extends heritage {} } catch (error) { threw = error instanceof TypeError; }
  check(threw, 'non-constructor heritage ' + index + ' throws TypeError');
});
check(reads === 0, 'prototype is not read from a non-constructor');

class Base {}
class Derived extends Base {}
check(new Derived() instanceof Base, 'constructor heritage');
class FromNull extends null {}
check(Object.getPrototypeOf(FromNull.prototype) === null, 'null heritage');
class Sub extends Map {}
check(new Sub() instanceof Map, 'built-in constructor heritage');
