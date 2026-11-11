// Inherited reads on Maps and Sets in loops: size getters, methods, and what
// happens when the prototype changes under a warmed-up site.
function sizes(c, n) { var t = 0; for (var i = 0; i < n; i++) t += c.size; return t; }
function reads(c, n) { var r; for (var i = 0; i < n; i++) r = c.has; return typeof r; }
var m = new Map([[1, 1], [2, 2]]), st = new Set([1, 2, 3]);
console.log(sizes(m, 100), sizes(st, 100), reads(m, 100), reads(st, 100));
m.set(3, 3); st.delete(1); console.log(sizes(m, 10), sizes(st, 10));
console.log(sizes(new Map(), 10), sizes(new Set([NaN, NaN]), 10));
var desc = Object.getOwnPropertyDescriptor(Map.prototype, 'size');
Object.defineProperty(Map.prototype, 'size', { get: function () { return 'patched'; }, configurable: true });
console.log(sizes(m, 3));
Object.defineProperty(Map.prototype, 'size', desc);
console.log(sizes(m, 3));
var own = new Map(); Object.defineProperty(own, 'size', { value: 42 }); console.log(sizes(own, 2));
class M2 extends Map { get size() { return super.size * 10; } }
console.log(sizes(new M2([[1, 1]]), 2));
var proxied = Object.create(m); try { sizes(proxied, 1); } catch (e) { console.log(e.name); }
Set.prototype.has = function () { return 'own has'; }; console.log(reads(st, 2), st.has(1));
console.log(Object.getOwnPropertyDescriptor(Set.prototype, 'size').get.call(st));
try { Object.getOwnPropertyDescriptor(Set.prototype, 'size').get.call(m); } catch (e) { console.log(e.name); }
