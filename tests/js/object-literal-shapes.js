// Object literal semantics the shaped path must keep.
const order = [];
const o = { b: (order.push('b'), 1), a: (order.push('a'), 2), 1: 'one', c: undefined };
console.log(order.join(''), Object.keys(o).join(','), JSON.stringify(o), o.c, 'c' in o);
const f = { g: function () {}, h: () => 1, k: class {} };
console.log(f.g.name, f.h.name, f.k.name);
let thrown;
try { const t = { x: 1, y: (() => { throw new Error('boom'); })() }; } catch (e) { thrown = e.message; }
console.log(thrown);
Object.defineProperty(Object.prototype, 'z', { set(v) { console.log('setter!'); }, configurable: true });
const z = { z: 5, w: 6 };
console.log(z.z, Object.getOwnPropertyDescriptor(z, 'z').writable, Object.keys(z).join());
delete Object.prototype.z;
const many = [];
for (let i = 0; i < 3; i++) many.push({ p: i, q: i * 2 });
many[1].r = 1; delete many[2].p;
console.log(JSON.stringify(many));
const p1 = { a: 1, b: 2 }, p2 = { b: 2, a: 1 };
console.log(Object.keys(p1).join(), Object.keys(p2).join(), Object.isFrozen(p1));
Object.freeze(p1);
const p3 = { a: 3, b: 4 };
p3.a = 9; console.log(p3.a, Object.isFrozen(p3), Object.getPrototypeOf(p3) === Object.prototype);
const proto = { __proto__: null, x: 1 }, shorthand = (() => { const __proto__ = 5; return { __proto__ }; })();
console.log(Object.getPrototypeOf(proto), Object.keys(shorthand).join(), shorthand.__proto__);
const six = { a: 1, b: 2, c: 3, d: 4, e: 5, f: 6 }, seven = { a: 1, b: 2, c: 3, d: 4, e: 5, f: 6, g: 7 };
console.log(Object.values(six).join(), Object.values(seven).join());
const dup = { a: 1, a: 2 };
console.log(dup.a, Object.keys(dup).length);
