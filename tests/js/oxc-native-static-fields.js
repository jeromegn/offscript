function eq(a, b) { if (a !== b) throw new Error(a + ' !== ' + b); }
var events = '';
function make(n) {
  class Parent { static get inherited() { return this.value + 1; } }
  class C extends Parent {
    static #method() { return n + 2; }
    static get #access() { return this.#hidden; }
    static set #access(v) { this.#hidden = v; }
    static value = (events += 'value;', n);
    static self = C;
    static #hidden = this.#method();
    static inheritedValue = super.inherited;
    static arrow = () => [this, new.target];
    static func = function () {};
    static inner = class {};
    static target = new.target;
    static read() { return this.#access; }
    static write(v) { this.#access = v; }
    static has(o) { return #hidden in o; }
    instance = this.constructor.value;
  }
  eq(C.self, C); eq(C.read(), n + 2); eq(C.inheritedValue, n + 1);
  eq(C.arrow()[0], C); eq(C.arrow()[1], undefined); eq(C.target, undefined);
  eq(C.func.name, 'func'); eq(C.arrow.name, 'arrow'); eq(C.inner.name, 'inner');
  eq(new C().instance, n); eq(C.has(C), true); eq(C.has({}), false);
  C.write(42); eq(C.read(), 42);
  eq(Object.keys(C).join(','), 'value,self,inheritedValue,arrow,func,inner,target');
  var A = class { static name = this.name; static self = this; };
  eq(A.name, 'A'); eq(A.self, A);
  return C;
}
for (var i = 0; i < 5; i++) make(i);
eq(events, 'value;'.repeat(5));
print('oxc static fields ok');
function blocks(n) {
  var value = 99;
  class C {
    static first = 1;
    static { eq(value, undefined); var value = n; this.second = value; this.read = () => value; }
    static { eq(value, undefined); var value = n + 1; this.third = value; this.read2 = () => value; }
    static fourth = this.second + this.third;
    static { let t = this; this.target = new.target; this.arrow = () => [t, this, new.target]; }
  }
  eq(value, 99); eq(C.second, n); eq(C.third, n + 1); eq(C.fourth, 2*n + 1);
  eq(C.read(), n); eq(C.read2(), n + 1); eq(C.target, undefined);
  eq(C.arrow()[0], C); eq(C.arrow()[1], C); eq(C.arrow()[2], undefined);
}
for (var pass = 0; pass < 4; pass++) blocks(pass);
function blockFunctions() {
  class C {
    static { this.value = f(); function f() { return 12; } }
  }
  eq(C.value, 12);
}
for (var pass = 0; pass < 4; pass++) blockFunctions();
function staticFailure() {
  var outer = 7, captured;
  var proto = { value: 11 };
  var object = {
    __proto__: proto,
    run() {
      try {
        class Broken {
          static { captured = () => Broken; throw 42; }
        }
      } catch (e) { eq(e, 42); }
      eq(super.value, 11);
      let after = outer;
      return after;
    }
  };
  eq(object.run(), 7); eq(typeof captured(), 'function');
}
for (var pass = 0; pass < 4; pass++) staticFailure();
