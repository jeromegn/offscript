function check(value, label) { if (!value) throw new Error(label); }
// Object.keys, create, getPrototypeOf, defineProperty, defineProperties and
// getOwnPropertyDescriptor are built-in functions: each has its specified
// length and name, and no own prototype property.
var expected = { keys:1, create:2, getPrototypeOf:1, defineProperty:3, defineProperties:2, getOwnPropertyDescriptor:2 };
for (var name in expected) {
  var descriptor = Object.getOwnPropertyDescriptor(Object, name);
  check(descriptor.value.length === expected[name], name + ' length');
  check(descriptor.value.name === name, name + ' name');
  check(!Object.prototype.hasOwnProperty.call(descriptor.value, 'prototype'), name + ' prototype');
}
// The Object constructor has length 1, and length precedes name in own keys.
check(Object.length === 1, 'Object.length');
check(Object.name === 'Object', 'Object.name');
var names = Object.getOwnPropertyNames(Object);
check(names.indexOf('length') === 0 && names.indexOf('name') === 1, 'length before name');
