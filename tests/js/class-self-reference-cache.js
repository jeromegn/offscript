// Reads of a class's own name from its methods are cached per closure
// scope (src/class_self.rs). Every evaluation of a class has its own
// binding; the inner binding is immutable and has a TDZ.
function make(tag) {
  return class Made {
    me() { return Made; }
    tag() { return tag; }
    later() { return () => Made; }
  };
}
const A = make("a"), B = make("b");
const a = new A(), b = new B();
for (let i = 0; i < 3; i++) {
  console.log(a.me() === A, b.me() === B, a.me() !== b.me(), a.later()() === A, b.later()() === B);
}

// The inner binding outlives reassignment of the outer one.
class D { me() { return D; } make() { return new D(); } }
const d = new D();
const first = d.me();
D = 1;
console.log(first === d.me(), typeof d.me(), d.make() instanceof first, D);

// A read before initialization throws and is not cached.
let early;
class E {
  [(() => { try { E; return "no"; } catch (error) { early = error.constructor.name; return "key"; } })()]() { return E; }
}
console.log(early, new E().key() === E);

// A parameter or local of the same name shadows the class.
class F {
  param(F) { return F; }
  local() { const F = 7; return F; }
  own() { return F; }
}
const f = new F();
console.log(f.param(3), f.local(), f.own() === F, f.param("x"), f.own() === F);

// Named class expressions and static methods.
const G = class Named { static self() { return Named; } inst() { return new Named(); } };
console.log(G.self() === G, G.self() === G, new G().inst() instanceof G);

// Methods called through another evaluation's prototype take over the site.
const P = make("p"), Q = make("q");
const meP = P.prototype.me, meQ = Q.prototype.me;
console.log(meP.call(null) === P, meQ.call(null) === Q, meP.call(null) === P, meQ.call(null) === Q);
