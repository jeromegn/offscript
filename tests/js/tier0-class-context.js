function check(actual, expected) {
  if (actual !== expected) throw new Error(actual + ' !== ' + expected);
}
var events = [];
class Root {
  constructor(n) { this.n = n; events.push('root'); }
  read() { return this.n; }
}
class Captured extends Root {
  constructor(n) {
    var value = n;
    function saved() { return ++value; }
    var self = () => this;
    var nested = () => () => this;
    try { self(); throw 0; } catch (e) { check(e instanceof ReferenceError, true); }
    super(n);
    this.saved = saved;
    this.self = self;
    this.nested = nested();
    this.method = () => super.read();
    this.target = () => new.target;
  }
}
class Fields extends Root {
  #value = (events.push('private'), this.n + 1);
  field = (events.push('field'), this.#method());
  arrow = () => this.#value;
  ['computed'] = this.n + 2;
  fromSuper = super.read();
  superArrow = () => super.read();
  #method() { return this.#value; }
  static #staticValue = 10;
  static publicValue = this.#staticValue;
  static { this.publicValue++; }
  constructor(n) { super(n); events.push('body'); this.read = function() { return n; }; }
}
class BaseFields {
  x = (events.push('base-field'), 3);
  #x = 4;
  get privateValue() { return this.#x; }
  constructor(n = (events.push('default'), 8)) { events.push('base-body'); this.read = () => n; }
}
class ArrowSuper extends Root {
  constructor(n) {
    var invoke = () => super(n);
    var self = () => this;
    invoke();
    check(self(), this);
    this.again = invoke;
  }
}
var escaped;
class Escaped extends Root {
  constructor(n) { escaped = () => super(n); return {other: true}; }
}
var shadow = 'outer';
class ShadowedBase {
  field = shadow;
  arrow = () => shadow;
  constructor(shadow = 'parameter') { this.parameter = shadow; }
}
class ShadowedDerived extends Root {
  field = shadow;
  arrow = () => shadow;
  constructor(shadow = 'parameter') { super(1); this.parameter = shadow; }
}
class NestedFields extends Root {
  constructor(n) {
    class Inner {
      value = n;
      self = () => this;
      target = () => new.target;
      #value = n + 1;
      static self = this;
      static arrow = () => this;
      static #s = n + 2;
      static v = this.#s;
      static { this.block = this; }
      read() { return this.#value; }
      constructor() {}
    }
    var inner = new Inner();
    super(n);
    this.inner = inner;
  }
}
var retained = [];
for (var i = 0; i < 4; i++) {
  var sb = new ShadowedBase(); var sd = new ShadowedDerived();
  check(sb.field, 'outer'); check(sb.arrow(), 'outer'); check(sb.parameter, 'parameter');
  check(sd.field, 'outer'); check(sd.arrow(), 'outer'); check(sd.parameter, 'parameter');
  var nestedFields = new NestedFields(i).inner;
  check(nestedFields.value, i); check(nestedFields.self(), nestedFields);
  check(nestedFields.target(), undefined); check(nestedFields.read(), i + 1);
  check(nestedFields.constructor.self, nestedFields.constructor);
  check(nestedFields.constructor.arrow(), nestedFields.constructor);
  check(nestedFields.constructor.block, nestedFields.constructor);
  check(nestedFields.constructor.v, i + 2);
  var c = new Captured(i);
  check(c.saved(), i + 1); check(c.saved(), i + 2);
  check(c.self(), c); check(c.nested(), c); check(c.method(), i); check(c.target(), Captured);
  retained.push(c);
  events = []; var f = new Fields(i);
  check(events.join(','), 'root,private,field,body');
  check(f.field, i + 1); check(f.arrow(), i + 1); check(f.computed, i + 2); check(f.fromSuper, i); check(f.superArrow(), i); check(f.read(), i); check(Fields.publicValue, 11);
  events = []; var b = new BaseFields();
  check(events.join(','), 'base-field,default,base-body'); check(b.read(), 8); check(b.privateValue, 4);
  events = []; var a = new ArrowSuper(i);
  check(events.join(','), 'root');
  events = []; try { a.again(); throw 0; } catch (e) { check(e instanceof ReferenceError, true); }
  check(events.join(','), 'root');
  check(new Escaped(i).other, true);
  var e = escaped(); check(e.n, i);
}
for (var j = 0; j < retained.length; j++) { check(retained[j].self(), retained[j]); check(retained[j].saved(), j + 3); }
// Annex B/native-owner boundaries can lower child creation through more than
// one control-flow path. Each class keeps its computed key and initializer.
function nativeOwner(take) {
  with ({}) {}
  if (take) {
    function make(key, value) {
      return class { [key] = value; constructor() { this.get = () => value; } };
    }
  }
  return make;
}
var make = nativeOwner(true);
for (var k = 0; k < 4; k++) { var K = make('k' + k, k); var item = new K(); check(item['k' + k], k); check(item.get(), k); }
var WithClass;
var withValues = { v: 8 };
with (withValues) {
  WithClass = class { field = (v += 1); read = () => v; constructor(v) {} };
}
var withInstance = new WithClass(100);
check(withInstance.field, 9); check(withInstance.read(), 9); check(withValues.v, 9);
print('tier0 class context ok');
