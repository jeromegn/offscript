function eq(a, b) { if (a !== b) throw new Error(String(a) + ' !== ' + String(b)); }
function make(n) {
  var C = class Self {
    constructor(v) { this.value = v; }
    read() { return this.value + n; }
    self() { return Self; }
    static self() { return Self; }
    static change() { Self = 1; }
  };
  class Decl extends C {
    constructor(v) { super(v); }
    self() { return Decl; }
    read() { return super.read() + 1; }
  }
  var original = Decl;
  Decl = null;
  eq(original.self(), C);
  eq(new original(n).self(), original);
  eq(new original(n).read(), 2 * n + 1);
  eq(C.self(), C);
  eq(C.name, 'Self'); eq(original.name, 'Decl');
  try { C.change(); throw 'missing'; } catch (e) { eq(e instanceof TypeError, true); }
  eq(typeof Self, 'undefined');
  return C;
}
function invalid() {
  var before = 7;
  try { class C extends C {} } catch (e) { eq(e instanceof ReferenceError, true); }
  eq(before, 7);
  return class After { self() { return After; } };
}
class Base {}
class Owner extends Base {
  constructor() {
    class Nested extends Base { self() { return Nested; } }
    var C = class Contextual { self() { return Contextual; } };
    super();
    this.nested = new Nested(); this.c = new C();
  }
}
var first = make(0);
var After = invalid();
var owner = new Owner();
for (var i = 0; i < 5; ++i) {
  eq(first.self(), first);
  eq(new first(i).read(), i);
  eq(new After().self(), After);
  eq(owner.nested.self().name, 'Nested'); eq(owner.c.self().name, 'Contextual');
}
print('oxc named class islands ok');
