function check(value, label) { if (!value) throw new Error(label); }
function describe(object, key) { return Object.getOwnPropertyDescriptor(object, key); }
function plainData(d, value, writable, enumerable, configurable) {
  return d !== undefined && d.value === value && d.writable === writable &&
    d.enumerable === enumerable && d.configurable === configurable;
}

check(Symbol.length === 0, 'Symbol.length is 0');
check(plainData(describe(Symbol, 'length'), 0, false, false, true), 'Symbol.length descriptor');
check(plainData(describe(Symbol, 'name'), 'Symbol', false, false, true), 'Symbol.name descriptor');
check(Object.getPrototypeOf(Symbol) === Function.prototype, 'Symbol inherits from Function.prototype');
var symbolIsConstructor = true;
try { Reflect.construct(String, [], Symbol); } catch (e) { symbolIsConstructor = false; }
check(symbolIsConstructor, 'Symbol can be a newTarget');
var newSymbolThrows = false;
try { new Symbol(); } catch (e) { newSymbolThrows = e instanceof TypeError; }
check(newSymbolThrows, 'new Symbol throws TypeError');

check(parseInt.length === 2 && parseInt.name === 'parseInt', 'parseInt name and length');
check(!Object.prototype.hasOwnProperty.call(parseInt, 'prototype'), 'parseInt has no prototype');
check(Number.parseInt === parseInt, 'Number.parseInt is the global parseInt');
check(plainData(describe(Number, 'parseInt'), parseInt, true, false, true), 'Number.parseInt is not enumerable');

check(Math[Symbol.toStringTag] === 'Math', 'Math toStringTag');
check(plainData(describe(Math, Symbol.toStringTag), 'Math', false, false, true), 'Math toStringTag descriptor');

check(Object.getPrototypeOf(RangeError) === Error, 'RangeError inherits from Error');
check(Object.getPrototypeOf(ReferenceError) === Error, 'ReferenceError inherits from Error');
check(Object.getPrototypeOf(SyntaxError) === Error, 'SyntaxError inherits from Error');
check(Object.getPrototypeOf(TypeError) === Error, 'TypeError inherits from Error');

check(Promise.name === 'Promise' && Promise.length === 1, 'Promise name and length');
check(plainData(describe(Promise, 'name'), 'Promise', false, false, true), 'Promise name descriptor');
check(plainData(describe(Promise, 'prototype'), Promise.prototype, false, false, false), 'Promise prototype descriptor');
check(Promise.prototype[Symbol.toStringTag] === 'Promise', 'Promise.prototype toStringTag');
