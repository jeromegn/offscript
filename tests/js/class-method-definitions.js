// Class method definitions: attributes, names, order, duplicates, accessors,
// static members, computed and symbol keys, and a body that throws part-way.
function describe(target, key) {
  var d = Object.getOwnPropertyDescriptor(target, key);
  if (!d) return String(key) + ':none';
  if ('value' in d) return String(key) + ':' + typeof d.value + (typeof d.value === 'function' ? '(' + d.value.name + '/' + d.value.length + ')' : '') + ' w' + +d.writable + 'e' + +d.enumerable + 'c' + +d.configurable;
  return String(key) + ':' + (d.get ? 'get(' + d.get.name + ')' : '-') + (d.set ? 'set(' + d.set.name + ')' : '-') + ' e' + +d.enumerable + 'c' + +d.configurable;
}
function show(label, C) {
  var p = C.prototype;
  console.log(label + ' proto: ' + Reflect.ownKeys(p).map(String).join(',') + ' | ' + Reflect.ownKeys(p).map(function (k) { return describe(p, k); }).join('; '));
  console.log(label + ' static: ' + Reflect.ownKeys(C).map(String).join(','));
}
var sym = Symbol('tag');
var computed = 'comp' + 'uted';
class A {
  b(x) { return 'b' + x; }
  a(x, y) { return 'a'; }
  dup() { return 1; }
  get acc() { return this._v; }
  set acc(v) { this._v = v; }
  dup() { return 2; }
  [computed]() { return 'c'; }
  [sym]() { return 's'; }
  0() { return 'zero'; }
  'quoted key'() {}
  10() {}
  async am() {}
  *gen() {}
  static s1() {}
  static get sg() { return 1; }
  ['constructor' + 'X']() {}
}
show('A', A);
var a = new A();
console.log(a.dup(), a.b(1), a.computed(), a[sym](), a[0](), (a.acc = 5, a.acc), A.prototype.dup.name, Object.keys(A.prototype).length);
class B { get x() { return 1; } x() { return 'method'; } }
show('B', B);
class C { x() { return 'method'; } get x() { return 'getter'; } }
show('C', C);
class D extends A { b() { return 'D' + super.b(2); } }
show('D', D);
console.log(new D().b(), Object.getPrototypeOf(D.prototype) === A.prototype);
try { (class { static ['proto' + 'type']() {} }); } catch (e) { console.log('computed static prototype: ' + e.name); }
var log = [];
try {
  (class F {
    one() {}
    [(log.push('key2'), 'two')]() {}
    [(function () { log.push('key3'); throw new Error('boom'); })()]() {}
    four() {}
  });
} catch (e) { console.log('throws: ' + e.message + ' ' + log.join()); }
class G { name() { return 'n'; } length() {} }
show('G', G);
console.log(G.name, G.length, new G().name());
function make(i) { return class { m() { return i; } n() {} }; }
var many = []; for (var i = 0; i < 30; i++) many.push(make(i));
console.log(many.map(function (K) { return new K().m(); }).join(','), Reflect.ownKeys(many[7].prototype).join());
Object.defineProperty(Object.prototype, 'inheritedSetterTrap', { set: function () { log.push('setter ran'); }, configurable: true });
class H { inheritedSetterTrap() { return 'own'; } }
console.log(new H().inheritedSetterTrap(), log.indexOf('setter ran'));
delete Object.prototype.inheritedSetterTrap;
class I { toString() { return 'I!'; } valueOf() { return 42; } }
console.log(String(new I()), +new I(), describe(I.prototype, 'toString'));
// The constructor's prototype property: non-writable, non-enumerable,
// non-configurable, in an ordinary own-key order with the statics.
class P { static s() {} m() {} }
var pd = Object.getOwnPropertyDescriptor(P, 'prototype');
console.log('prototype attrs', pd.writable, pd.enumerable, pd.configurable, Reflect.ownKeys(P).join());
P.prototype = {};
console.log('assignment ignored', Object.getPrototypeOf(new P()) === Object.getOwnPropertyDescriptor(P, 'prototype').value);
try { (function () { 'use strict'; P.prototype = {}; })(); } catch (e) { console.log('strict assignment', e.name); }
try { Object.defineProperty(P, 'prototype', { value: {} }); } catch (e) { console.log('redefine', e.name); }
console.log('delete', delete P.prototype, typeof P.prototype);
class Q extends P { static t() {} }
var qd = Object.getOwnPropertyDescriptor(Q, 'prototype');
console.log('derived prototype attrs', qd.writable, qd.enumerable, qd.configurable, Reflect.ownKeys(Q).join(), Object.getPrototypeOf(Q.prototype) === P.prototype);
var BigProto = class { a1() {} a2() {} a3() {} a4() {} a5() {} a6() {} a7() {} a8() {} a9() {} a1() { return 'last'; } };
console.log('many methods', Reflect.ownKeys(BigProto.prototype).join(), new BigProto().a1());
