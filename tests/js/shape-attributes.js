const out = console.log;
function read(o) { return o.x; }
function write(o, v) { o.x = v; return o.x; }
function desc(o, k) {
  const d = Object.getOwnPropertyDescriptor(o, k);
  return [d.enumerable, d.configurable, d.writable, typeof d.get, typeof d.set].join(':');
}
const o = {x: 1, y: 2};
for (let i = 0; i < 8; i++) write(o, i);
Object.defineProperty(o, 'x', {writable: false, enumerable: false});
out(read(o), write(o, 20), Object.keys(o).join(','), desc(o, 'x'));
Object.defineProperty(o, 'x', {get() { return this.y + 1; }, configurable: true});
out(read(o), Reflect.get(o, 'x', {y: 40}), Reflect.set(o, 'x', 100), desc(o, 'x'));
Object.defineProperty(o, 'x', {value: 12, writable: true, enumerable: true});
out(read(o), write(o, 22), JSON.stringify(o));
const p = {z: 10, get x() { return this.y; }, set x(v) { this.y = v + 1; }};
const c = Object.create(p); c.y = 30;
out(read(c), write(c, 40), c.y, Object.hasOwn(c, 'x'));
Object.defineProperty(p, 'x', {value: 50, writable: false});
out(read(c), write(c, 60), Object.hasOwn(c, 'x'));
Object.defineProperty(p, 'x', {value: 70, writable: true});
out(write(c, 80), p.x, Object.hasOwn(c, 'x'));
for (const freeze of [false, true]) {
  let calls = 0;
  const f = {a: 1, get x() { return this.a + 1; }, set x(v) { calls += v; }};
  Object.defineProperty(f, 'hidden', {value: 9, configurable: true, writable: true});
  if (freeze) Object.freeze(f); else Object.seal(f);
  f.a = 4; f.x = 3;
  out(f.a, f.x, calls, Object.isSealed(f), Object.isFrozen(f), Object.keys(f).join(','));
  out(desc(f, 'a'), desc(f, 'x'), desc(f, 'hidden'), Reflect.set(f, 'hidden', 11));
  out(JSON.stringify(f), Reflect.deleteProperty(f, 'a'), Reflect.defineProperty(f, 'a', {enumerable: false}));
}
const q = {get first() { delete this.second; return 1; }, second: 2, last: 3};
out(JSON.stringify(q), Object.keys(q).join(','));
const a = {};
Object.defineProperties(a, {x: {value: 1, enumerable: true, configurable: true}, y: {get() { return 2; }, enumerable: true, configurable: true}});
a.z = 3;
delete a.x;
out(Object.keys(a).join(','), JSON.stringify(a), desc(a, 'y'));
delete a.y; a.x = 4;
out(Object.keys(a).join(','), JSON.stringify(a));
class Base { m() { return this.v; } get x() { return this.v + 1; } }
class Child extends Base { constructor() { super(); this.v = 8; } }
const child = new Child();
out(read(child), child.m(), Object.keys(Base.prototype).join(','));
Object.freeze(Base.prototype);
out(read(child), child.m(), Object.isFrozen(Base.prototype));
const r = {x: 7};
Object.defineProperty(r, 'x', {enumerable: false});
Object.setPrototypeOf(r, {x: 8, y: 9});
const seen = []; for (const k in r) seen.push(k);
out(seen.join(','));
const key = 'dynamic' + 'Attr'; const dyn = {};
Object.defineProperty(dyn, key, {value: 1, writable: true, enumerable: true, configurable: true});
Object.seal(dyn); dyn[key] = 3;
out(dyn[key], Object.keys(dyn).join(','), Object.isSealed(dyn));
const sym = Symbol('s'); dyn[sym] = 1;
out(Object.getOwnPropertySymbols(dyn).length);
const arr = [1, 2]; Object.defineProperty(arr, 'x', {get() { return this.length; }, enumerable: true});
Object.freeze(arr); out(read(arr), Object.isFrozen(arr));
const proxy = new Proxy({x: 3}, {get(t, k, r) { return Reflect.get(t, k, r) + 1; }});
out(read(proxy));
