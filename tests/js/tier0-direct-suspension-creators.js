function check(value, label) { if (!value) throw Error(label); }
function* declaredGenerator(value) { yield value; }
async function declaredAsync(value) { return await Promise.resolve(value + 1); }
var namedGenerator = function* inner() { yield inner; return typeof inner; };
var asyncGenerator = async function* (value) { yield await Promise.resolve(value); };
var lexical = { value: 7, make() { return async () => this.value; } };
var object = { value: 8, *generator() { yield this.value; }, async method() { return this.value + 1; }, async *asyncGenerator() { yield this.value + 2; } };
class Base { value = 11; method() { return this.value; } }
class Derived extends Base {
  *generator() { yield super.method(); yield new.target; }
  async method() { return await super.method(); }
  async *asyncGenerator() { yield await super.method(); }
}
var instance = new Derived();
var iterator = instance.generator();
check(iterator.next().value === 11 && iterator.next().value === undefined && iterator.next().done, 'generator method context');
var namedIterator = namedGenerator();
check(namedIterator.next().value === namedGenerator && namedIterator.next().value === 'function', 'generator self binding');
var sloppySelf = function selfName() { selfName = 4; return selfName; };
check(sloppySelf() === sloppySelf, 'sloppy immutable self binding');
var strictSelf = function strictName() { 'use strict'; strictName = 4; };
var strictFailed = false;
try { strictSelf(); } catch (e) { strictFailed = e instanceof TypeError; }
check(strictFailed, 'strict immutable self binding');
check(declaredGenerator(5).next().value === 5, 'declaration');
check(object.generator().next().value === 8, 'object generator receiver');
check(Object.prototype.hasOwnProperty.call(object.generator, 'prototype'), 'generator method prototype');
check(!Object.prototype.hasOwnProperty.call(object.method, 'prototype'), 'async method prototype');
check(!Object.prototype.hasOwnProperty.call(lexical.make(), 'prototype'), 'async arrow prototype');
var failed = false;
try { new declaredGenerator(); } catch (e) { failed = e instanceof TypeError; }
check(failed, 'generator nonconstructor');
// Unsupported cold bodies still require no native compilation at creation.
var cold = async function coldBody() { with ({ value: 3 }) { return value; } };
check(cold.name === 'coldBody', 'cold async creation');
Promise.all([
  declaredAsync(2), lexical.make()(), object.method(), instance.method(),
  asyncGenerator(13).next().then(result => result.value),
  object.asyncGenerator().next().then(result => result.value),
  instance.asyncGenerator().next().then(result => result.value)
]).then(function (values) {
  check(values.join(',') === '3,7,9,11,13,10,11', 'suspension values');
  print('direct suspension creators passed');
});
