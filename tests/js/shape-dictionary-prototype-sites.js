function read(o) { return o.x; }
function call(o) { return o.m(); }
const p = {};
for (let i = 0; i < 100; i++) p['k' + i] = i;
p.x = 1; p.m = function () { return this.y; };
const a = Object.create(p); a.y = 7;
for (let i = 0; i < 12; i++) { read(a); call(a); }
console.log(read(a), call(a));
p.x = 2;
console.log(read(a));
Object.defineProperty(p, 'x', {get() { return this.y + 10; }, configurable: true});
console.log(read(a));
Object.defineProperty(p, 'x', {value: 3, writable: true});
console.log(read(a));
for (let i = 0; i < 90; i++) delete p['k' + i];
console.log(read(a), call(a));
delete p.x; p.x = 4;
console.log(read(a), Object.keys(p).slice(-2).join(','));
Object.defineProperty(p, 'm', {get() { return function () { return this.y + 20; }; }, configurable: true});
console.log(call(a));
const q = {x: 5, m() { return this.y + 30; }};
const b = Object.create(q); b.y = 8;
for (let i = 0; i < 12; i++) { read(a); read(b); call(a); call(b); }
console.log(read(a), read(b), call(a), call(b));
Object.freeze(p);
console.log(read(a), call(a), Object.isFrozen(p));
