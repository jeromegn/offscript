function eq(a, b, m) { if (a !== b) throw new Error((m || '') + ': ' + a + ' !== ' + b); }
function throws(f, type, m) {
  try { f(); } catch (e) { if (!(e instanceof type)) throw new Error(m + ': wrong error ' + e); return; }
  throw new Error(m + ': no error');
}

// loop closures with per-iteration copies
(function () {
  var fs = [];
  for (let i = 0; i < 4; i++) fs.push(() => i);
  eq(fs.map(f => f()).join(), '0,1,2,3', 'for let');
  var gs = [];
  for (let i = 0; i < 3; i++) { gs.push(() => i); i += 0; }
  eq(gs[2](), 2, 'for let body');
  var hs = [];
  for (const k of ['a', 'b']) hs.push(() => k);
  eq(hs[0]() + hs[1](), 'ab', 'for of');
  var js = [];
  for (const k in { x: 1, y: 2 }) js.push(() => k);
  eq(js[0]() + js[1](), 'xy', 'for in');
  // closure mutating loop variable
  var ks = [];
  for (let i = 0; i < 6; i++) { ks.push(() => i++); }
  eq(ks[0](), 0); eq(ks[0](), 1);
})();

// block-level captured let/const and shadowing
(function () {
  let x = 1;
  var r = [];
  {
    let x = 2;
    r.push(() => x);
    {
      const x = 3;
      r.push(() => x);
    }
    r.push(() => x);
  }
  r.push(() => x);
  eq(r.map(f => f()).join(), '2,3,2,1', 'shadowing');
  x = 10;
  eq(r[3](), 10, 'outer write');
})();

// TDZ
(function () {
  throws(() => { y; let y = 1; }, ReferenceError, 'tdz read');
  throws(() => { y = 2; let y = 1; }, ReferenceError, 'tdz write');
  throws(() => { typeof y; let y = 1; }, ReferenceError, 'tdz typeof');
  var early = () => z;
  throws(early, ReferenceError, 'closure tdz');
  let z = 5;
  eq(early(), 5, 'closure after init');
  const c = 1;
  throws(() => { c = 2; }, TypeError, 'const write');
  throws(() => { c += 2; }, TypeError, 'const compound');
  eq(c, 1);
  function f() { return g(); }
  throws(f, ReferenceError, 'class tdz');
  class g {}
})();

// catch parameters captured
(function () {
  var fs = [];
  for (var i = 0; i < 3; i++) {
    try { throw i * 2; } catch (e) { fs.push(() => e); }
  }
  eq(fs.map(f => f()).join(), '0,2,4', 'catch');
  try { throw { a: 1, b: 2 }; } catch ({ a, b }) { fs.push(() => a + b); }
  eq(fs[3](), 3, 'catch destructure');
  var e = 'outer';
  try { throw 'inner'; } catch (e) { e = 'changed'; }
  eq(e, 'outer', 'catch shadow');
})();

// class name bindings and private names
(function () {
  class A {
    #v = 1;
    static make() { return new A(); }
    get v() { return this.#v; }
    inc() { this.#v++; return this; }
  }
  eq(A.make().inc().inc().v, 3, 'class');
  let B = class Named { who() { return Named.name; } };
  eq(new B().who(), 'Named', 'class expr name');
  var C = class { static s = 5; static { this.t = this.s + 1; } };
  eq(C.t, 6, 'static block');
})();

// named function expressions
(function () {
  var fact = function f(n) { return n <= 1 ? 1 : n * f(n - 1); };
  eq(fact(5), 120, 'named fe');
  var g = function h() { h = 1; return typeof h; };
  eq(g(), 'function', 'named fe sloppy write');
  var k = function m() { 'use strict'; m = 1; };
  throws(k, TypeError, 'named fe strict write');
})();

// switch lexical scope
(function (n) {
  var r = [];
  switch (n) {
    case 1: let a = 'one'; r.push(() => a);
    case 2: let b = 'two'; r.push(() => b); break;
    default: r.push(() => 'd');
  }
  eq(r.map(f => f()).join(), 'one,two', 'switch');
})(1);

// parameters with expressions (TDZ) and body vars
(function () {
  function f(a, b = a + 1, c = () => a + b) { var a; return c(); }
  eq(f(1), 3, 'defaults');
  function g(a = b, b) { return a; }
  throws(() => g(), ReferenceError, 'param tdz');
  function h(x, y = () => x) { var x = 2; return [x, y()]; }
  eq(h(1).join(), '2,1', 'body var copies param');
  function d({ p, q } = { p: 1, q: 2 }) { return () => p + q; }
  eq(d()(), 3, 'destructured params');
})();

// arguments
(function () {
  function f(a) { arguments[0] = 9; return a; }
  eq(f(1), 9, 'mapped');
  function g(a) { 'use strict'; arguments[0] = 9; return a; }
  eq(g(1), 1, 'unmapped');
  function h() { let x = 1; return (() => arguments.length + x)(); }
  eq(h(1, 2, 3), 4, 'arrow arguments');
  function k(a) { { let b = 2; return () => arguments[0] + b; } }
  eq(k(5)(), 7, 'block closure arguments');
})();

// compound assignment, increments through references
(function () {
  let s = 0;
  const add = v => { s += v; };
  for (let i = 0; i < 5; i++) { add(i); s++; }
  eq(s, 15, 'compound');
  let t = 'a';
  { let u = 'b'; t += u; (() => { u += t; })(); eq(u, 'bab', 'inner compound'); }
  eq(t, 'ab');
  var o = { v: 1 };
  let w = o;
  w.v += 1;
  eq(o.v, 2);
  let [m, n] = [1, 2];
  [m, n] = [n, m];
  eq(m * 10 + n, 21, 'destructuring assignment');
  ({ m, n } = { m: 7, n: 8 });
  eq(m + n, 15);
})();

// try/finally with scopes and early exits
(function () {
  function f(n) {
    let r = [];
    outer: for (let i = 0; i < n; i++) {
      for (let j = 0; j < n; j++) {
        if (j == 2) continue outer;
        if (i == 3) break outer;
        try { if (j == 1) return r; } finally { r.push(() => i * 10 + j); }
      }
    }
    return r;
  }
  var r = f(5);
  eq(r.map(g => g()).join(), '0,1', 'finally closures');
  function g() { let x = 1; try { let x = 2; throw () => x; } catch (h) { return h() + x; } }
  eq(g(), 3, 'throw closure');
})();

// while/do-while loops with closures
(function () {
  var r = [];
  var i = 0;
  while (i < 3) { let j = i; r.push(() => j); i++; if (i > 10) break; }
  do { let j = i; r.push(() => j); i++; } while (i < 5);
  eq(r.map(f => f()).join(), '0,1,2,3,4', 'while');
})();

// recursion and nested functions with lexical environments
(function () {
  function walk(n) {
    const self = n;
    let acc = [];
    if (n > 0) { let child = walk(n - 1); acc.push(() => self + ':' + child.map(f => f()).join('|')); }
    else acc.push(() => 'leaf');
    return acc;
  }
  eq(walk(2)[0](), '2:1:leaf', 'recursion');
})();

// generators and async keep working
(function () {
  function* gen() { let x = 1; for (let i = 0; i < 3; i++) yield () => x + i; }
  eq([...gen()].map(f => f()).join(), '1,2,3', 'generator');
})();

// typeof undeclared, globals through block scopes
(function () {
  { let q = 1; eq(typeof undeclaredThing, 'undefined'); eq(typeof q, 'number'); }
  eq(typeof Math, 'object');
  { let z = 2; eq((() => Math.max(z, 1))(), 2); }
})();

// sloppy function in block (Annex B)
(function () {
  { function inner() { return 1; } }
  eq(inner(), 1, 'annex b');
  if (true) { function cond() { return 2; } }
  eq(cond(), 2, 'annex b if');
})();

// closures created in loops over a captured outer let
(function () {
  let count = 0;
  const fns = [];
  for (let i = 0; i < 3; i++) {
    let local = i * 2;
    fns.push(() => { count += local; return count; });
  }
  fns.forEach(f => f());
  eq(count, 6, 'count');
})();

print('lexical ok');

// The rest: environments of functions that keep them, read through slots.
(function () {
  // class fields and static blocks see enclosing lexical bindings
  let base = 10;
  class F {
    a = base + 1;
    static s = base * 2;
    static { let local = base + this.s; this.t = () => local; }
  }
  eq(new F().a, 11, 'field');
  eq(F.s, 20, 'static field');
  eq(F.t(), 30, 'static block closure');
  base = 0;
  eq(new F().a, 1, 'field reads current binding');
})();

(function () {
  // closures in loop conditions and updates
  var seen = [];
  for (let i = 0; seen.push(() => i), i < 2; i++) {}
  eq(seen.map(f => f()).join(), '0,1,2', 'condition closures');
  var up = [];
  for (let i = 0; i < 2; up.push(() => i), i++) {}
  eq(up.map(f => f()).join(), '1,2', 'update closures');
  // labelled continue out of a nested block in a for-let body
  var labelled = [];
  outer: for (let i = 0; i < 3; i++) {
    { let j = i * 2; labelled.push(() => j + i); if (i == 1) continue outer; }
  }
  eq(labelled.map(f => f()).join(), '0,3,6', 'labelled continue');
})();

(function () {
  // with statements keep name lookup
  function within(o) { let k = 1; with (o) { return () => k + v; } }
  eq(within({ v: 2 })(), 3, 'with');
  eq(within({ v: 2, k: 10 })(), 12, 'with shadows');
})();

(function () {
  // getters and methods in object literals capture block bindings
  let n = 1;
  var o;
  { let m = 5; o = { get g() { return m + n; }, f() { m++; return m; } }; }
  eq(o.g, 6); eq(o.f(), 6); eq(o.g, 7, 'getter sees write');
  // deleting bindings
  function del() { return delete arguments; }
  eq(del(), false, 'delete arguments');
  function delVar() { var q = 1; return delete q; }
  eq(delVar(), false, 'delete var');
})();

(function () {
  // deep chains: a closure reads bindings of several enclosing functions,
  // some keeping block environments
  function a(x) {
    let ax = x + 1;
    try {
      return function b(y) {
        for (let i = 0; i < 1; i++) {
          let bi = y + i;
          return () => { try { return ax + bi + x; } finally { ax++; } };
        }
      };
    } catch (e) { return null; }
  }
  var c = a(1)(10);
  eq(c(), 13, 'deep 1');
  eq(c(), 14, 'deep 2');
})();

(function () {
  // a closure that runs before a block's let is initialized
  var early;
  {
    early = () => late;
    throws(early, ReferenceError, 'block tdz');
    let late = 'set';
    eq(early(), 'set', 'block initialized');
  }
  // parameter scope closures do not see body declarations
  var x = 'outer';
  function p(f = () => x) { var x = 'body'; return f(); }
  eq(p(), 'outer', 'parameter scope');
  function q(a, f = () => a) { a = 2; return f(); }
  eq(q(1), 2, 'parameter write');
})();

// Uninitialized bindings, where a check is and is not needed.
(function () {
  var keep = [];
  throws(() => { switch (1) { case 0: let a = 1; keep.push(() => a); case 1: return a; } }, ReferenceError, 'switch skip');
  eq((() => { switch (0) { case 0: let a = 1; keep.push(() => a); case 1: return a; } })(), 1, 'switch fall');
  throws(() => { function g() { return k; } g(); const k = 1; keep.push(() => k); }, ReferenceError, 'hoisted fn');
  eq((() => { let out = 0; for (let i = 0; i < 3; i++) { let v = i * 2; keep.push(() => v); out += v; out += v; } return out; })(), 12, 'loop');
  throws(() => { for (let i = 0; i < 2; i++) { if (i == 1) { keep.push(() => w); return w; } let w = i; keep.push(() => w); } }, ReferenceError, 'second iteration');
  eq((() => { let r = 0; try { let t = 5; keep.push(() => t); r = t; throw 1; } catch (e) { r += 1; } return r; })(), 6, 'try');
  throws(() => { try { throw 0; } catch (e) { return q; } finally { } let q = 2; keep.push(() => q); }, ReferenceError, 'catch before init');
  eq((() => { let s; keep.push(() => s); if (true) s = 1; return s; })(), 1, 'let without init');
  throws(() => { let z = z + 1; keep.push(() => z); }, ReferenceError, 'self reference');
  eq((() => { const c = 1; keep.push(() => c); let n = 0; while (n < 3) { n += c; } return n; })(), 3, 'while');
  eq((function f(a, b = a) { keep.push(() => b); return b; })(4), 4, 'param tdz init');
  throws(() => (function (a = b, b) { keep.push(() => a); return a; })(), ReferenceError, 'param order');
  eq((() => { label: { let m = 1; keep.push(() => m); if (m) break label; m = 2; } return 'ok'; })(), 'ok', 'labelled block');
  eq((() => { class K { static v = 3; } keep.push(() => K); return K.v; })(), 3, 'class');
  throws(() => { new K2(); class K2 {} keep.push(() => K2); }, ReferenceError, 'class tdz');

})();
// Parameters declared after defaults and patterns, with hoisted functions
// capturing them.
(function () {
  function f(a, b = false, c = 3) { return g(); function g() { return a + c + (b ? 1 : 0); } }
  eq(f(1), 4, 'constant defaults');
  eq(f(1, true, 5), 7, 'given defaults');
  function h({ x, y }, z) { var w = x + y + z; return () => w + x; }
  eq(h({ x: 1, y: 2 }, 3)(), 7, 'pattern parameter');
  function k(o = {}, { p = 5 } = o) { return () => p; }
  eq(k()(), 5, 'pattern default');
  var order = [];
  var source = { get v() { order.push('get'); return 2; } };
  function m({ v }, w = v * 2) { order.push('body'); return () => v + w; }
  eq(m(source)(), 6, 'getter in pattern');
  eq(order.join(), 'get,body', 'getter order');
  function n(a, b = a + 1) { var a = 10; return [a, b]; }
  eq(n(1).join(), '10,2', 'body var after parameter default');
  function q(...rest) { return () => rest.length; }
  eq(q(1, 2, 3)(), 3, 'rest');
})();
print('environments ok');
