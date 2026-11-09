// Polymorphic method and inherited reads take the chain cache's record for
// each receiver shape (fs_read_chain_direct, src/lookups.rs
// `fs_read_method_other_shape`). Prototype changes must still show.
"use strict";
function eq(a, b, m) { if (!Object.is(a, b)) throw new Error(m + ': ' + a + ' !== ' + b); }
class Base { run() { return 'base'; } get kind() { return 'k'; } }
class Mid extends Base {}
class A extends Base { constructor() { super(); this.a = 1; } run() { return 'a'; } }
class B extends Mid { constructor() { super(); this.b = 1; this.bb = 2; } }
class C extends Mid { constructor() { super(); this.c = 1; } }
function D() { this.d = 1; } D.prototype.run = function () { return 'd'; };
function call(o) { return o.run(); }
function read(o) { return o.missing; }
function kind(o) { return o.kind; }
const os = [new A(), new B(), new C(), new D()];
const expect = () => ['a', Base.prototype.run.call(os[1]), Base.prototype.run.call(os[2]), 'd'];
function round(tag) {
  const e = expect();
  for (let r = 0; r < 30; r++) for (let i = 0; i < 4; i++) {
    eq(call(os[i]), e[i], tag + ' run ' + i);
    eq(read(os[i]), undefined, tag + ' missing ' + i);
  }
}
round('initial');
for (let r = 0; r < 30; r++) for (let i = 0; i < 3; i++) eq(kind(os[i]), 'k', 'accessor ' + i);
// Replace the method at the holder, two levels up.
Base.prototype.run = function () { return 'base2'; };
round('replaced');
// Shadow it at the intermediate level.
Mid.prototype.run = function () { return 'mid'; };
for (let r = 0; r < 30; r++) { eq(call(os[1]), 'mid', 'shadow B'); eq(call(os[2]), 'mid', 'shadow C'); eq(call(os[0]), 'a', 'A'); }
// An accessor replaces it.
Object.defineProperty(Mid.prototype, 'run', { get() { return () => 'getter'; }, configurable: true });
for (let r = 0; r < 30; r++) { eq(call(os[1]), 'getter', 'getter B'); eq(call(os[3]), 'd', 'D'); }
delete Mid.prototype.run;
round('deleted');
// The name appears on a prototype: an absent record no longer holds.
Base.prototype.missing = 7;
for (let r = 0; r < 30; r++) for (let i = 0; i < 3; i++) eq(read(os[i]), 7, 'added ' + i);
eq(read(os[3]), undefined, 'D still lacks it');
delete Base.prototype.missing;
// Another prototype for one receiver.
const x = new C(); Object.setPrototypeOf(x, D.prototype);
for (let r = 0; r < 30; r++) { eq(call(x), 'd', 'setPrototypeOf'); eq(call(os[2]), 'base2', 'C kept'); }
// An own property shadows for one shape only.
const y = new B(); y.run = () => 'own';
for (let r = 0; r < 30; r++) { eq(call(y), 'own', 'own'); eq(call(os[1]), 'base2', 'B kept'); }
print('ok');
