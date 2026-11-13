function check(a, b) { if (!Object.is(a, b)) throw new Error(String(a) + ' != ' + String(b)); }
function count(v) { let n = 0; for (let i = 0; i < v.length; i++) n++; return n; }
function positive(v, update) { let n = 0; for (let i = 0; i < 4; i++) { if (0 < v.length) n++; if (update) update(i); } return n; }
function changing(v) { let n = 0; for (let i = 0; i < 4; i++) { if (0 < v.length) n++; if (i === 1) v = {length: 0}; } return n; }
let kinds = [Uint8Array, Int8Array, Uint8ClampedArray, Uint16Array, Int16Array, Uint32Array, Int32Array, Float16Array, Float32Array, Float64Array, BigInt64Array, BigUint64Array];
for (let repeat = 0; repeat < 12; repeat++) for (let K of kinds) check(count(new K(7)), 7);
check(count('abc'), 3); check(count([1, 2]), 2); check(count({length: 2.5}), 3);
let gets = 0; check(count({get length() { gets++; return 3; }}), 3); check(gets, 4);
let traps = 0; check(count(new Proxy({length: 2}, {get(t, k) { traps++; return t[k]; }})), 2); check(traps, 3);
class Sub extends Uint8Array {};
class Short extends Uint8Array { get length() { return 2; } };
check(count(new Sub(5)), 5); check(count(new Short(5)), 2);
let v = new Uint8Array(5); check(changing(v), 2);
Object.defineProperty(v, 'length', {value: 2, configurable: true}); check(count(v), 2);
delete v.length; check(count(v), 5);
check(positive(v, i => { if (i === 1) Object.defineProperty(v, 'length', {value: 0, configurable: true}); }), 2);
delete v.length;
Object.defineProperty(Uint8Array.prototype, 'length', {value: 1, configurable: true}); check(count(v), 1);
delete Uint8Array.prototype.length; check(count(v), 5);
let p = Object.getPrototypeOf(Uint8Array.prototype), d = Object.getOwnPropertyDescriptor(p, 'length');
check(positive(v, i => { if (i === 1) Object.defineProperty(p, 'length', {get() { return 0; }, configurable: true}); }), 2);
Object.defineProperty(p, 'length', d); check(count(v), 5);
Object.defineProperty(p, 'length', {value: 2, configurable: true}); check(count(v), 2);
Object.defineProperty(p, 'length', d);
Object.setPrototypeOf(v, {length: 3}); check(count(v), 3);
Object.setPrototypeOf(v, Uint8Array.prototype); check(count(v), 5);
let b = new ArrayBuffer(8, {maxByteLength: 16}), track = new Uint16Array(b), fixed = new Uint16Array(b, 2, 2);
check(positive(track, i => { if (i === 0) b.resize(0); if (i === 2) b.resize(8); }), 2);
check(positive(fixed, i => { if (i === 0) b.resize(2); if (i === 2) b.resize(8); }), 2);
let detached = new Uint8Array(3); check(positive(detached, i => { if (i === 0) detached.buffer.transfer(); }), 1); check(count(detached), 0);
for (let value of [null, undefined]) { let threw = false; try { count(value); } catch (e) { threw = e instanceof TypeError; } check(threw, true); }
check(count(new DataView(new ArrayBuffer(8))), 0);
console.log('native lengths ok');
