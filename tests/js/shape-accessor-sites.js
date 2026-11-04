function read(o) { return o.x; }
function call(o) { return o.m(); }
const a = {y: 10, get x() { return this.y + 1; }, get m() { return function () { return this.y + 2; }; }};
const b = {y: 20, get x() { return this.y + 3; }, get m() { return function () { return this.y + 4; }; }};
for (let i = 0; i < 20; i++) { read(a); call(a); read(b); call(b); }
console.log(read(a), read(b), call(a), call(b));
Object.defineProperty(a, 'x', {value: 30, writable: true, configurable: true});
console.log(read(a), read(b));
Object.defineProperty(a, 'x', {get() { Object.defineProperty(this, 'x', {value: 40, configurable: true}); return 31; }, configurable: true});
console.log(read(a), read(a), read(b));
delete a.x;
console.log(read(a));
a.x = 50;
console.log(read(a));
Object.defineProperty(b, 'x', {get: undefined, set(v) { this.y = v; }, configurable: true});
console.log(read(b));
b.x = 60;
console.log(b.y, call(b));
Object.freeze(b);
console.log(read(b), call(b), Object.isFrozen(b));
const c = {get x() { return this === c; }};
console.log(read(c), read(c));
