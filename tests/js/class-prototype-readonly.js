// A class constructor's "prototype" is non-writable, non-enumerable and
// non-configurable, with or without a heritage.
function check(value, label) { if (!value) throw new Error(label); }
function assertReadonly(F, label) {
  var before = F.prototype;
  var d = Object.getOwnPropertyDescriptor(F, 'prototype');
  check(d.writable === false && d.enumerable === false && d.configurable === false, label + ' attributes');
  F.prototype = {};
  check(F.prototype === before, label + ' value is unchanged by a sloppy write');
}
class Base {}
class Derived extends Base {}
class NullBase extends null {}
assertReadonly(Base, 'base class');
assertReadonly(Derived, 'derived class');
assertReadonly(NullBase, 'null heritage class');
check(Object.getPrototypeOf(Derived.prototype) === Base.prototype, 'heritage prototype chain');
