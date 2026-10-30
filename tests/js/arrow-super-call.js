// super() called from an arrow function inside a derived constructor binds
// the constructor's this, and the constructor sees the binding afterwards.
function check(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + String(actual));
}
function expectError(type, fn, label) {
  try { fn(); } catch (e) {
    if (!(e instanceof type)) throw new Error(label + ': wrong error ' + e);
    return;
  }
  throw new Error(label + ': did not throw');
}

var count = 0;
class A { constructor() { count++; } }

// Called again after this is bound: the parent constructor runs, then the
// second binding is rejected.
class AfterSuper extends A {
  constructor() {
    super();
    this.again = () => super();
  }
}
var instance = new AfterSuper();
expectError(ReferenceError, () => instance.again(), 'second super()');
check(count, 2, 'parent ran twice');

count = 0;
class Immediate extends A { constructor() { (_ => super())(); } }
var created = new Immediate();
check(count, 1, 'immediate arrow count');
check(created instanceof Immediate, true, 'immediate arrow instance');

// The arrow never runs, and the constructor returns a primitive.
class NeverCalled extends A {
  constructor() {
    var f = () => super();
    try { return 0; } catch (e) { f(); }
  }
}
expectError(TypeError, () => new NeverCalled(), 'primitive return');

// this is read before the arrow can bind it.
class ReadsThisFirst extends A {
  constructor() {
    var init = () => super();
    var source = { get a() { init(); } };
    ({ a: this.target } = source);
  }
}
expectError(ReferenceError, () => new ReadsThisFirst(), 'this before super');

class Arguments extends A {
  constructor(value) {
    var init = (n) => { super(); this.value = n; return this; };
    var result = init(value);
    this.sameObject = result === this;
  }
}
var withArguments = new Arguments(5);
check(withArguments.value, 5, 'value');
check(withArguments.sameObject, true, 'same object');
check(withArguments instanceof Arguments, true, 'arguments instance');

class Nested extends A {
  constructor() {
    var outer = () => { var inner = () => super(); inner(); return this; };
    check(outer() === this, true, 'nested arrows');
  }
}
check(new Nested() instanceof Nested, true, 'nested instance');

class Before extends A {
  constructor() {
    try { this; } catch (e) { this.caught = e instanceof ReferenceError; }
  }
}
expectError(ReferenceError, () => new Before(), 'this before super() in the constructor');
print('arrow super call ok');
