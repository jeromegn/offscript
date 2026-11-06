function check(v, label) { if (!v) throw Error(label); }
var log = [];
class Base {
  constructor(n) { this.n = n; this.target = new.target; }
  method() { return this.n; }
  get value() { return this.n + 1; }
  set value(v) { this.n = v - 1; }
  static /* source modifier */ method() { return 3; }
  static get getter() { return 4; }
}
class Child extends Base {
  constructor(n) { super(n + 1); }
  method() { return super.method() + 2; }
  static method() { return super.method() + 4; }
  [log.push('key') && 'computed']() { return super.value; }
}
for (var staticCalls = 0; staticCalls < 3; staticCalls++) check(Child.method() === 7 && Base.getter === 4, 'static method promotion');
var c = new Child(8);
check(c.method() === 11 && c.computed() === 10, 'methods');
check(c.target === Child && Child.method() === 7, 'metadata');
c.value = 20;
check(c.n === 19 && c.value === 20, 'accessors');
check(log.join(',') === 'key', 'computed order');
check(Object.getOwnPropertyDescriptor(Child, 'prototype').writable === false, 'prototype');
check(!Object.getOwnPropertyDescriptor(Child.prototype, 'method').enumerable, 'method flags');
var Named = class Inner { self() { return Inner; } };
check(new Named().self() === Named && Named.name === 'Inner', 'self name');
var Anonymous = class { method() { return 5; } };
check(Anonymous.name === 'Anonymous' && new Anonymous().method() === 5, 'inferred name');
var failed = false;
try { Base(); } catch (e) { failed = e instanceof TypeError; }
check(failed, 'construct only');
var order = [];
class Fields extends Child {
  #x = (order.push('private'), this.n + 1);
  field = (order.push('field'), super.method());
  [order.push('computed') && 'keyed'] = this.#x;
  static first = (order.push('static'), this.later());
  static later() { return 17; }
  #method() { return this.#x; }
  get #accessor() { return this.#method(); }
  read() { return this.#accessor; }
  static #value = 6;
  static read() { return this.#value; }
}
check(order.join(',') === 'computed,static', 'static and key order');
var f = new Fields(3);
check(f.read() === 5 && f.field === 6 && f.keyed === 5, 'instance fields');
check(Fields.first === 17 && Fields.read() === 6, 'static fields');
check(order.join(',') === 'computed,static,private,field', 'field initialization order');
class DefaultFields { x = 12; }
class DefaultDerivedFields extends DefaultFields { y = this.x + 1; }
check(new DefaultDerivedFields().y === 13, 'default constructor fields');
var classTDZ = false;
try { (class Inner { [Inner]() {} }); } catch (e) { classTDZ = e instanceof ReferenceError; }
check(classTDZ, 'computed key tdz');
var mixedRegExp = /x/, MixedClass = class extends Base {
  [/computed/.source]() { return super.method(); }
};
check(new MixedClass(22).computed() === 22, 'mixed declaration and computed island');
var assignedClass;
assignedClass = class { static observed = this.name; };
check(assignedClass.observed === 'assignedClass', 'assigned class named evaluation');
class ArrowFields { action = () => { super.result = 23; }; }
var arrowFields = new ArrowFields();
arrowFields.action();
check(arrowFields.result === 23, 'field arrow home object');
check(Child.toString().indexOf('class Child extends Base') === 0, 'class source');
print('direct class evaluation passed');
