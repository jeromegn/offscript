function check(value, label) { if (!value) throw new Error(label); }

var desc = Object.getOwnPropertyDescriptor(Array, Symbol.species);
check(desc !== undefined, 'Array[Symbol.species] is an own property');
check(typeof desc.get === 'function', 'Array[Symbol.species] has a getter');
check(desc.set === undefined, 'Array[Symbol.species] has no setter');
check(desc.enumerable === false, 'Array[Symbol.species] is not enumerable');
check(desc.configurable === true, 'Array[Symbol.species] is configurable');
check(desc.get.name === 'get [Symbol.species]', 'Array[Symbol.species] getter name');
check(Array[Symbol.species] === Array, 'Array[Symbol.species] returns the receiver');

class Sub extends Array {}
check(Sub[Symbol.species] === Sub, 'subclass inherits the species getter');
