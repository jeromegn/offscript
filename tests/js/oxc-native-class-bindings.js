function classBindingFactory(n) {
  var early = false;
  try { C; } catch (e) { early = e instanceof ReferenceError; }
  if (!early) throw new Error('declaration TDZ');
  class C {
    constructor(x) { this.x = x; }
    self() { return C; }
    change() { C = 1; }
    static nameRead() { return C; }
  }
  var saved = C;
  var instance = new C(n);
  if (instance.self() !== saved || C.nameRead() !== saved) throw new Error('inner class name');
  var immutable = false;
  try { instance.change(); } catch (e) { immutable = e instanceof TypeError; }
  if (!immutable) throw new Error('inner name mutable');
  C = null;
  if (instance.self() !== saved || C !== null) throw new Error('outer name alias');
  var Named = class Inner {
    constructor() { this.target = new.target; }
    static self() { return Inner; }
    self() { return Inner; }
  };
  var named = new Named();
  if (Named.toString().indexOf('class Inner') !== 0 || saved.toString().indexOf('class C') !== 0) throw new Error('class source site');
  if (Named.name !== 'Inner' || named.self() !== Named || Named.self() !== Named || named.target !== Named) throw new Error('named expression');
  var outer = 'outer';
  try { var invalid = class outer extends outer {}; } catch (e) {
    if (!(e instanceof ReferenceError)) throw e;
  }
  if (outer !== 'outer' || typeof Inner !== 'undefined') throw new Error('class scope leaked');
  {
    class Block { value() { return n; } }
    var closure = () => Block;
  }
  if (new (closure())().value() !== n || typeof Block !== 'undefined') throw new Error('block class');
  class Base { value() { return this.x; } }
  class Derived extends Base { constructor(x) { super(); this.x = x; } value() { return super.value() + 1; } }
  class Private {
    static #method() { return n; }
    static get #value() { return n; }
    static set #value(x) { n = x; }
    static read() { return this.#method() + this.#value; }
    static write(x) { this.#value = x; }
    static method() { return this.#method; }
    static has(o) { return #method in o; }
  }
  if (Private.read() !== n * 2 || !Private.has(Private) || Private.has({})) throw new Error('private static brand');
  if (Private.method().name !== '#method' || Reflect.ownKeys(Private).includes('#method')) throw new Error('private reflection');
  var wrongBrand = false;
  try { Private.read.call({}); } catch (e) { wrongBrand = e instanceof TypeError; }
  if (!wrongBrand) throw new Error('private static receiver');
  Private.write(n + 10);
  if (Private.read() !== n * 2) throw new Error('private static accessor');
  var Anonymous = class { static #method() { return n; } static read() { return this.#method(); } };
  if (Anonymous.read() !== n) throw new Error('anonymous private scope');
  return new Derived(instance.x).value();
}
for (var classBindingIndex = 0; classBindingIndex < 4; ++classBindingIndex) {
  if (classBindingFactory(classBindingIndex) !== classBindingIndex + 1) throw new Error('class result');
}
function privateClassFactory(v) {
  return class { static #read() { return v; } static read() { return this.#read(); } };
}
var privateClassA = privateClassFactory(10), privateClassB = privateClassFactory(20);
var privateClassC = privateClassFactory(30), privateClassD = privateClassFactory(40);
if (privateClassA.read() !== 10 || privateClassB.read() !== 20 || privateClassC.read() !== 30 || privateClassD.read() !== 40) throw new Error('private scope lifetime');
print('oxc class bindings ok');
