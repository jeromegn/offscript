// Astral source prefix: 🧪
function eq(a, b) { if (a !== b) throw new Error(a + ' !== ' + b); }
function make(seed, Base) {
  var Empty = class {};
  var Value = class {
    constructor(n) { this.n = n; }
    get value() { return this.n + seed; }
    set value(n) { this.n = n - seed; }
    method(n) { return this.value + n; }
    static read() { return seed; }
    '\ud800'() { return seed; }
    123() { return seed + 1; }
    *values() { yield this.n; }
    async later() { return this.value; }
  }, Derived = class extends Base {
    constructor(n) { super(n + seed); }
    read() { return super.read() + seed; }
  };
  var Default = class extends Base {}, Null = class extends null {};
  return [Empty, Value, Derived, Default, Null, class { method() { return seed; } }];
}
function Base(n) { this.n = n; this.target = new.target; }
Base.prototype.read = function () { return this.n; };
function checkLater(n) { eq(n, 20); }
for (var i = 0; i < 4; i++) {
  var classes = make(i, Base);
  var Empty = classes[0], Value = classes[1], Derived = classes[2], Default = classes[3];
  eq(Value.length, 1); eq(Derived.length, 1); eq(Default.length, 0);
  eq(Empty.name, 'Empty'); eq(Value.name, 'Value'); eq(Derived.name, 'Derived'); eq(classes[5].name, '');
  eq(new Empty() instanceof Empty, true);
  var value = new Value(10); eq(value.value, 10 + i); value.value = 20; eq(value.n, 20 - i);
  eq(value.method(2), 22); eq(Value.read(), i); eq(value['\ud800'](), i); eq(value[123](), i + 1); eq(value.values().next().value, 20 - i);
  value.later().then(checkLater);
  var made = new Derived(3); eq(made.read(), 3 + i + i); eq(made.target, Derived);
  eq(Object.getPrototypeOf(Derived), Base); eq(Object.getPrototypeOf(Derived.prototype), Base.prototype);
  eq(Derived.prototype.constructor, Derived); eq(new Default(7).n, 7); eq(new Default().target, Default);
  eq(Object.getPrototypeOf(classes[4].prototype), null);
  var caught = false; try { new classes[4](); } catch (e) { caught = e instanceof TypeError; } eq(caught, true);
  caught = false; try { Value(); } catch (e) { caught = e instanceof TypeError; } eq(caught, true);
  caught = false; try { Empty(); } catch (e) { caught = e instanceof TypeError; } eq(caught, true);
  caught = false; try { Derived(); } catch (e) { caught = e instanceof TypeError; } eq(caught, true);
  eq(Object.getOwnPropertyDescriptor(Value, 'prototype').writable, false);
  eq(Object.getOwnPropertyDescriptor(Value.prototype, 'method').enumerable, false);
  eq(Object.getOwnPropertyDescriptor(Value.prototype, 'value').get.name, 'get value');
  eq(Value.prototype.method.name, 'method'); eq(Object.hasOwn(Value.prototype.method, 'prototype'), false);
  eq(classes[5].prototype.method(), i);
  eq(Value.toString().indexOf('class {'), 0);
}
print('oxc native class islands ok');
