// Reads of names held several prototypes up (fs_read_inherited_at's holder
// cache): the holder must follow every change of the chain and of the
// levels between.
var out = [];
class K1 { m() { return 'k1'; } get g() { return 'g1'; } }
class K2 extends K1 {} class K3 extends K2 {} class K4 extends K3 {}
class K5 extends K4 {} class K6 extends K5 {} class K7 extends K6 {}
function call(o) { return o.m(); }
function read(o) { return o.g; }
var c = new K7();
for (var i = 0; i < 4; i++) out.push(call(c), read(c));
K4.prototype.m = function () { return 'k4'; };
for (var i = 0; i < 2; i++) out.push(call(c));
delete K4.prototype.m;
out.push(call(c));
Object.defineProperty(K3.prototype, 'g', { get: function () { return 'g3'; }, configurable: true });
out.push(read(c));
delete K3.prototype.g;
out.push(read(c));
var other = Object.create(K5.prototype);
out.push(call(other), read(other));
Object.setPrototypeOf(K6.prototype, K2.prototype);
K2.prototype.m = function () { return 'k2'; };
out.push(call(c), call(other));
class L1 { m() { return 'l1'; } } class L2 extends L1 {} class L3 extends L2 {}
class L4 extends L3 {} class L5 extends L4 {} class L6 extends L5 {}
var d = new L6();
for (var i = 0; i < 3; i++) out.push(call(d), call(c));
Object.setPrototypeOf(c, L3.prototype);
out.push(call(c));
L1.prototype.m = function () { return 'l1 again'; };
out.push(call(d), call(c));
var many = [];
for (var i = 0; i < 1500; i++) {
  var level = Object.create(i % 2 ? K1.prototype : L1.prototype);
  for (var j = 0; j < 5; j++) level = Object.create(level);
  many.push(level);
}
var counts = {};
for (var i = 0; i < many.length; i++) { var v = call(many[i]); counts[v] = (counts[v] || 0) + 1; }
out.push(JSON.stringify(counts));
console.log(out.join(' '));
