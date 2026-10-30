// A class with a null heritage has a null prototype chain for its instances, but
// its constructor inherits from Function.prototype, as for a plain class.
function check(value, label) { if (!value) throw new Error(label); }
class Foo extends null {}
check(Object.getPrototypeOf(Foo.prototype) === null, 'instance prototype is null');
check(Object.getPrototypeOf(Foo) === Function.prototype, 'constructor inherits Function.prototype');
check(Foo.prototype.constructor === Foo, 'prototype.constructor is Foo');
class Bar extends Object {}
check(Object.getPrototypeOf(Bar) === Object, 'ordinary heritage is unchanged');
