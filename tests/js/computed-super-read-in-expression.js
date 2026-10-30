// A computed super property read inside a larger expression or as a
// statement must leave exactly one value.
class A {
  get x() { return 1; }
  m() { return "a"; }
}
class B extends A {
  sum() { return 10 + super["x"]; }
  statement() { super["x"]; return "ok"; }
  call() { const key = "m"; return super[key]() + super[key](); }
}
const b = new B();
console.log(b.sum(), b.statement(), b.call());
const base = { y: 2 };
const derived = { __proto__: base, twice() { return super["y"] * 2; } };
console.log(derived.twice());
