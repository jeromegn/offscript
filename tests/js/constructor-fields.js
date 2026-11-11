// Constructor field runs: `this.a = a; this.b = b; ...` at the start of a
// function (src: vendor/jawsm/src/oxc.rs, oxc_field_run). Each case repeats
// enough to record the run, then changes the conditions.
function keys(o) { return Object.keys(o).join(',') + '=' + Object.keys(o).map(function (k) { return o[k]; }).join(','); }
function P(a, b, c) { this.a = a; this.b = b; this.c = c; }
var log = [];
for (var i = 0; i < 5; i++) log.push(keys(new P(i, 'x', null)));
console.log(log.join(' '));
// A setter on the prototype, added after the run was recorded.
var seen = [];
Object.defineProperty(P.prototype, 'b', { set: function (v) { seen.push(v); }, get: function () { return 'got'; }, configurable: true });
var p = new P(1, 2, 3);
console.log(keys(p), p.b, seen.join(','), Object.prototype.hasOwnProperty.call(p, 'b'));
delete P.prototype.b;
console.log(keys(new P(4, 5, 6)));
// A read-only property on the prototype chain.
function Q(a, b) { this.a = a; this.b = b; }
for (var j = 0; j < 4; j++) new Q(j, j);
Object.defineProperty(Object.prototype, 'b', { value: 'ro', writable: false, configurable: true });
var q = new Q(1, 2);
console.log(keys(q), q.b);
delete Object.prototype.b;
console.log(keys(new Q(7, 8)));
// Called as a method or with call: the run stores into an existing object.
var target = {};
for (var m = 0; m < 3; m++) P.call({}, 1, 2, 3);
P.call(target, 'm', 'n', 'o');
console.log(keys(target));
var full = { z: 1 };
P.call(full, 1, 2, 3);
console.log(keys(full));
var frozen = Object.freeze({});
'use strict';
try { P.call(frozen, 1, 2, 3); console.log('frozen', keys(frozen)); } catch (e) { console.log('frozen', e.constructor.name); }
// Reflect.construct with another prototype, and a Proxy as new.target's prototype.
function Other() {}
Other.prototype.kind = 'other';
var r = Reflect.construct(P, [1, 2, 3], Other);
console.log(keys(r), r.kind, Object.getPrototypeOf(r) === Other.prototype);
var trapped = [];
var proxyProto = new Proxy({}, { set: function (t, k, v, recv) { trapped.push(k); return Reflect.set(t, k, v, recv); }, defineProperty: function (t, k, d) { trapped.push('def:' + k); return Reflect.defineProperty(t, k, d); } });
function Proxied() {}
Proxied.prototype = proxyProto;
var viaProxy = Reflect.construct(P, [1, 2, 3], Proxied);
console.log(keys(viaProxy), trapped.join(','));
// Subclasses and classes, with field initialisers.
class A { constructor(x, y) { this.x = x; this.y = y; } }
class B extends A { constructor(x, y, z) { super(x, y); this.z = z; } }
class C { w = 'w'; constructor(x, y) { this.x = x; this.y = y; } }
var out = [];
for (var k = 0; k < 4; k++) out.push(keys(new A(k, k)) + '/' + keys(new B(k, k, k)) + '/' + keys(new C(k, k)));
console.log(out.join(' '));
// The run stops at the first statement that is not a plain store; `this`
// escaping or returning early in the rest behaves as before.
var escaped;
function E(a, b) { this.a = a; escaped = this; this.b = b; if (a) return { other: true }; this.c = 3; }
for (var e = 0; e < 3; e++) new E(0, e);
console.log(keys(escaped), keys(new E(1, 2)), keys(escaped));
function D(a, b) { this.a = a; this.a = b; this.b = a; }
console.log(keys(new D(1, 2)), keys(new D(3, 4)));
function L(a, b) { this.a = a || 'none'; this.b = b ? 'yes' : 'no'; this.c = -1; this.d = 'lit'; this.e = null; this.f = true; }
console.log(keys(new L(0, 1)), keys(new L(5, 0)), keys(new L()));
// A prototype that is later given an own data property shadowing a name.
function S(a) { this.a = a; this.s = a; }
for (var t = 0; t < 3; t++) new S(t);
S.prototype.s = 'proto';
var s1 = new S(9);
console.log(keys(s1), s1.s, Object.getPrototypeOf(s1).s);
// setPrototypeOf on the prototype after recording.
function T(a) { this.a = a; this.t = a; }
for (var u = 0; u < 3; u++) new T(u);
var setterLog = [];
Object.setPrototypeOf(T.prototype, { set t(v) { setterLog.push(v); } });
var t1 = new T(4);
console.log(keys(t1), setterLog.join(','));
// Prototype defaults (writable data) are shadowed; one later made read-only
// stops the store, as in a sloppy assignment.
function Color(r, g, b) { if (!r) r = 0.5; this.red = r; this.green = g; this.blue = b; }
Color.prototype = { red: 0, green: 0, blue: 0, constructor: Color };
var colors = [];
for (var w = 0; w < 4; w++) colors.push(keys(new Color(w, 1, 2)));
console.log(colors.join(' '));
Object.defineProperty(Color.prototype, 'green', { writable: false });
var c2 = new Color(3, 4, 5);
console.log(keys(c2), c2.green, Object.prototype.hasOwnProperty.call(c2, 'green'));
function Mid(a, b) { var t = a + 1; log.length = 0; this.a = t; this.b = b; this.c = a; }
console.log(keys(new Mid(1, 2)), keys(new Mid(3, 4)), keys(new Mid(5, 6)));
// Many prototypes through one run: misses give the cache up, results stay.
function M(a, b) { this.a = a; this.b = b; }
var shapes = [];
for (var v = 0; v < 24; v++) {
  function Proto() {}
  Proto.prototype['p' + v] = v;
  var made = v % 2 ? new M(v, -v) : Reflect.construct(M, [v, -v], Proto);
  shapes.push(keys(made));
}
console.log(shapes.slice(0, 3).join(' '), shapes.slice(-2).join(' '));
// A method whose run overwrites existing fields.
function Counter() { this.n = 0; this.m = 0; }
Counter.prototype.reset = function (n) { this.n = n; this.m = n; };
var counter = new Counter();
for (var c = 0; c < 5; c++) counter.reset(c);
console.log(keys(counter));
