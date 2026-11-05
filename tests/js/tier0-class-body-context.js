function check(a, b) { if (a !== b) throw new Error(String(a) + ' != ' + String(b)); }
function throws(f, type) { try { f(); } catch(e) { check(e instanceof type, true); return; } throw new Error('missing throw'); }
var saved = [], effects = [];
class Base { constructor(n) { this.n = n; effects.push(n); } read() { return this.n; } }
class Derived extends Base {
  constructor(n) {
    var self = () => this;
    var target = () => new.target;
    var nested = () => () => this;
    var callSuper = () => super(...[n]);
    var item = { call: () => self(), target: () => new.target };
    var Inner = class { static value = n; };
    throws(self, ReferenceError);
    check(target(), Derived); check(item.target(), Derived); check(Inner.value, n);
    callSuper();
    this.self = self; this.nested = nested(); this.callSuper = callSuper;
    this.readSuper = () => super.read(); this.item = item;
    saved.push(self);
  }
}
class MethodArrow extends Base {
  #constant() { return 12; }
  create() { return () => super.read(); }
  privateMethod() { return () => this.#constant(); }
}
class Fields extends Base {
  #x = 10;
  #method(v) { return this.#x + v; }
  get #value() { return this.#x; }
  set #value(v) { this.#x = v; }
  static #s = 9;
  static read(o) { return o.#s; }
  constructor(n) { var obj = { a: 1 }; super(n); check(obj.a, 1); }
  operations(o) {
    check(#x in o, true); check(#x in {}, false);
    check(o.#x++, 10); check(++o.#x, 12); check(o.#x += 2, 14);
    check(o.#method(1), 15); check((o.#method)(2), 16);
    check(o?.#x, 14); check(null?.#x, undefined); check(o.#method?.(3), 17);
    o.#value = 20; check(o.#value, 20);
    [o.#x] = [30]; check(o.#x, 30);
    check(o.#x ??= 50, 30);
    throws(() => ({}).#x, TypeError); throws(() => (#x in null), TypeError);
    return () => this.#x;
  }
  outer() {
    let outer = this;
    return class Inner {
      #y = 40;
      #x = 50;
      read() { return [outer.#value, this.#y, this.#x].join(','); }
      constructor() { check(outer.#value, 30); }
    };
  }
}
class IslandSuper extends Base {
  field = 6;
  constructor(n) {
    var C = class extends (super(n), Base) { static target = new.target; };
    check(this.field, 6); check(C.target, undefined);
    this.target = new.target;
  }
}
var old;
for (var i = 0; i < 4; i++) {
  var island = new IslandSuper(i); check(island.n, i); check(island.target, IslandSuper);
  var ma = new MethodArrow(i); var ms = ma.create(); var mp = ma.privateMethod();
  for (var repeat = 0; repeat < 4; repeat++) { check(ms(), i); check(mp(), 12); }
  var d = new Derived(i);
  check(d.self(), d); check(d.nested(), d); check(d.item.call(), d); check(d.readSuper(), i);
  throws(d.callSuper, ReferenceError);
  var f = new Fields(i); var read = f.operations(f); check(read(), 30);
  var I = f.outer(); check(new I().read(), '30,40,50'); check(Fields.read(Fields), 9);
  if (!old) old = {d: d, read: read};
}
check(saved[0](), old.d); check(old.read(), 30);
function makeTarget() { return () => new.target; }
for (var j = 0; j < 4; j++) { check(makeTarget()(), undefined); check(new makeTarget()(), makeTarget); }
function classTarget() {
  var C = class extends (new.target || Base) {};
  return C;
}
for (var v = 0; v < 4; v++) {
  check(Object.getPrototypeOf(classTarget()), Base);
  check(Object.getPrototypeOf(new classTarget()), classTarget);
}
function sloppyMaker() { return () => { __tier0Sloppy = 1; return new.target; }; }
var sloppyArrow = sloppyMaker();
for (var q = 0; q < 4; q++) check(sloppyArrow(), undefined);
check(__tier0Sloppy, 1);
delete globalThis.__tier0Sloppy;
var sloppyObject = { __proto__: {value: 7}, method() { return () => { __tier0Sloppy = 2; return [super.value, new.target]; }; } };
var sloppySuper = sloppyObject.method();
for (var q = 0; q < 4; q++) { check(sloppySuper()[0], 7); check(sloppySuper()[1], undefined); }
check(__tier0Sloppy, 2);
delete globalThis.__tier0Sloppy;
print('tier0 class body context ok');
