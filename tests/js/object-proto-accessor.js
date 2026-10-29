function check(value, label) { if (!value) throw new Error(label); }
// Object.prototype.__proto__ is a non-enumerable, configurable accessor.
var descriptor = Object.getOwnPropertyDescriptor(Object.prototype, '__proto__');
check(typeof descriptor.get === 'function' && typeof descriptor.set === 'function', 'accessor');
check(descriptor.enumerable === false && descriptor.configurable === true, 'attributes');
check(({}).__proto__ === Object.prototype, 'getter');
check(descriptor.get.call(Object.create(null)) === null, 'getter on null prototype');
var prototype = { x: 1 };
var child = {};
child.__proto__ = prototype;
check(Object.getPrototypeOf(child) === prototype, 'setter');
var primitive = {};
primitive.__proto__ = 5;
check(Object.getPrototypeOf(primitive) === Object.prototype, 'primitive argument is ignored');
var threw = false;
try { Object.prototype.__proto__ = {}; } catch (error) { threw = error instanceof TypeError; }
check(threw, 'immutable prototype throws TypeError');
threw = false;
try { Object.preventExtensions({}).__proto__ = {}; } catch (error) { threw = error instanceof TypeError; }
check(threw, 'non-extensible receiver throws TypeError');
