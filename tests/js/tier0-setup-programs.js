function check(ok) { if (!ok) throw Error('setup'); }
var events = [];
function make(seed, Base) {
  class Local extends Base {
    constructor(value) { super(value); this.seed = seed; }
    method() { return this.seed + this.value; }
    get doubled() { return this.method() * 2; }
    static nameOf() { return Local.name; }
  }
  return Local;
}
class Base { constructor(value) { this.value = value; } }
var first = make(10, Base);
var second = make(20, Base);
check(first !== second && first.prototype.method !== second.prototype.method);
check(new first(3).method() === 13 && new second(4).doubled === 48);
check(first.nameOf() === 'Local');
for (var n = 0; n < 4; n++) {
  var hot = make(n, Base);
  check(new hot(5).method() === n + 5);
}
check(new first(7).method() === 17);
print('fresh, captures, promotion');
function named(seed) {
  var C = class { constructor() { this.seed = seed; } method() { return this.seed; } };
  return C;
}
var anonymous = named(41);
check(anonymous.name === 'C' && new anonymous().method() === 41);
print('inferred name');
function throwing(Base) { return class extends Base { constructor() { super(); } }; }
var count = 0;
try { throwing({}); } catch (e) { check(e instanceof TypeError); count++; }
try { throwing({}); } catch (e) { check(e instanceof TypeError); count++; }
check(count === 2);
check(new (throwing(Base))() instanceof Base);
print('exceptions clear frames');
var reentered;
function heritage() { reentered = named(9); return Base; }
function nested() {
  return class extends heritage() { constructor(value) { super(value); } valueOf() { return this.value; } };
}
check(new (nested())(8).valueOf() === 8 && new reentered().method() === 9);
print('reentry');
class Root { constructor(value) { this.value = value; this.target = new.target; } }
function defaults() {
  var A = class extends Root {}, B = class extends A {};
  return B;
}
var One = defaults(), Two = defaults();
var instance = new One(23);
check(One !== Two && instance.value === 23 && instance.target === One);
check(instance instanceof Root && instance instanceof One);
check(One.name === 'B' && Object.getOwnPropertyDescriptor(One, 'prototype').writable === false);
check(String(One).indexOf('class extends A') >= 0);
print('default constructors and sources');
