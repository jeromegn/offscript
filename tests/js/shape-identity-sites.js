const out = console.log;
function read(o) { return o.x; }
function write(o, v) { o.x = v; }
const a = {x: 1, y: 2}; const b = {y: 2, x: 3};
const dictionary = {}; for (let i = 0; i < 80; i++) dictionary['key' + i] = i;
dictionary.x = 9;
function f() {} f.x = 11;
const getter = {get x() { return 13; }};
const fixed = {}; Object.defineProperty(fixed, 'x', {value: 15});
let sum = 0;
for (let i = 0; i < 40; i++) {
  for (const o of [a, b, dictionary, f, getter, fixed]) sum += read(o);
}
out(sum);
for (const o of [a, dictionary, a, f, a, b, a]) write(o, 7);
out(a.x, a.y, b.x, b.y, dictionary.x, f.x);
delete a.x; a.x = 17;
out(read(a), read(b));
Object.defineProperty(a, 'x', {get() { return this.y + 20; }, configurable: true});
out(read(a));
Object.defineProperty(a, 'x', {value: 5, writable: true});
out(read(a));
write(a, 6); Object.freeze(a); write(a, 7);
out(read(a), Reflect.set(a, 'x', 100));
const shapes = [
  {x: 1}, {a: 0, x: 2}, {b: 0, x: 3}, {c: 0, x: 4},
  {d: 0, x: 5}, {e: 0, x: 6}, {g: 0, x: 7}, {h: 0, x: 8}
];
sum = 0;
for (let round = 0; round < 30; round++) {
  for (const o of shapes) { sum += read(o); write(o, read(o) + 1); }
}
out(sum, shapes.map(read).join(','));
for (const o of shapes) { delete o.x; Object.defineProperty(o, 'x', {get() { return 40; }, configurable: true}); }
out(shapes.map(read).join(','));
