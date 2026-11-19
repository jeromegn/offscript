// The live callee can be captured before an adapter or a bound function runs.
const dp = Object.defineProperty, many = Object.defineProperties, create = Object.create;
const proto = { p: 7 };
const make = create.bind(null);
const define = dp.bind(null);
const bag = { a: { value: 1, configurable: true }, b: { value: 2 } };
function check() {
  const o = Reflect.apply(create, null, [proto, bag]);
  many.call(null, o, { c: { value: 3 } });
  Reflect.apply(dp, null, [o, 'd', { value: 4 }]);
  define(o, 'e', { value: 5 });
  const child = make(o, { f: { value: 6 } });
  console.log(child.p, child.a, child.b, child.c, child.d, child.e, child.f);
}
check(); check(); check();
const apply = Reflect.apply;
console.log(apply(create, null, [null]) instanceof Object);
const unbound = Function.prototype.apply;
try { unbound(null, [proto]); } catch (e) { console.log(e.name); }
