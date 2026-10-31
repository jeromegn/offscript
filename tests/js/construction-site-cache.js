// Every `new` site caches its constructor's prototype (or its record) and
// metadata (NewSite): reassigned and redefined prototypes, non-object
// prototypes, constructors returning objects, new.target, bound, derived,
// Proxy and builtin constructors, several constructors at one site, and
// instances of growing sizes.
function K(o) { this.o = o; }
var a = new K(1), b = new K(2);
console.log(a.o, b.o, Object.getPrototypeOf(a) === K.prototype, a instanceof K);
var old = K.prototype; K.prototype = { tag: 'new' };
var c = new K(3);
console.log(c.tag, Object.getPrototypeOf(c) === K.prototype, Object.getPrototypeOf(a) === old);
K.prototype = 5; var d = new K(4); console.log(Object.getPrototypeOf(d) === Object.prototype);
Object.defineProperty(K, 'prototype', { value: { tag: 'defined' } }); var e = new K(5); console.log(e.tag);
function N(x) { this.x = x; this.y = x; this.z = x; this.w = x; this.v = x; }
for (var i = 0; i < 3; i++) { var n = new N(i); } console.log(Object.keys(n).join(), n.v);
function T() { return { other: 1 }; } console.log(new T().other);
function NT() { this.t = new.target === NT; } console.log(new NT().t);
var B = K.bind(null, 9); var f = new B(); console.log(f.o, f instanceof K);
class A { constructor(x) { this.x = x; } } class D extends A { constructor() { super(7); this.d = 1; } }
var g = new D(); console.log(g.x, g.d, g instanceof A, g instanceof D);
var P = new Proxy(K, {}); var h = new P(8); console.log(h.o);
function make() { return function L(v) { this.v = v; }; } var L1 = make(), L2 = make();
for (var i = 0; i < 4; i++) { var Lc = i % 2 ? L1 : L2; var l = new Lc(i); } console.log(l.v, l instanceof L1, Object.getPrototypeOf(l) === L1.prototype);
console.log(new Map([[1,2]]).get(1), new Date(0).getTime(), new Array(3).length);
function G() { this.a = 1; } G.prototype = null; var gg = new G(); console.log(Object.getPrototypeOf(gg) === Object.prototype);
function Grow(n) { for (var i = 0; i < n; i++) this['k' + i] = i; }
var g1 = new Grow(10), g2 = new Grow(2), g3 = new Grow(12); console.log(Object.keys(g1).length, Object.keys(g2).length, Object.keys(g3).length, g3.k11);
// Class fields installed together; instances whose
// size depends on their arguments.
class FieldsF { a = 0; b = 0; c = 1; constructor(v) { this.d = v; } }
var xs = []; for (var i = 0; i < 6; i++) xs.push(new FieldsF(i));
console.log(JSON.stringify(xs[5]), Object.keys(xs[0]).join());
class FieldsG extends FieldsF { e = 2; } var g = new FieldsG(9); console.log(JSON.stringify(g));
function Grows(n) { this.n = n; if (n > 2) { this.extra = 1; this.more = 2; this.lots = 3; this.x4 = 4; this.x5 = 5; this.x6 = 6; this.x7 = 7; } }
var hs = []; for (var i = 0; i < 8; i++) hs.push(new Grows(i)); console.log(hs.map(function (h) { return Object.keys(h).length; }).join());
