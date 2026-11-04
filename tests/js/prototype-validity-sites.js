const out = console.log;
function read(o) { return o.x; }
function call(o) { return o.m(); }
const root = {x: 1, m() { return this.y; }};
const middle = Object.create(root); const leaf = Object.create(middle);
const a = Object.create(leaf); a.y = 4;
const b = Object.create({x: 2, m() { return this.y + 1; }}); b.y = 8;
for (let i = 0; i < 20; i++) { read(a); call(a); }
out(read(a), call(a), read(b), call(b), read(a), call(a));
root.x = 3;
out(read(a));
middle.x = 7;
out(read(a));
delete middle.x;
out(read(a));
Object.defineProperty(root, 'x', {get() { return this.y + 10; }, configurable: true});
out(read(a));
Object.defineProperty(root, 'x', {value: 11, writable: true});
out(read(a));
Object.setPrototypeOf(middle, {x: 21, m() { return this.y + 2; }});
out(read(a), call(a));
Object.setPrototypeOf(a, {x: 31, m() { return this.y + 3; }});
out(read(a), call(a));
const proto = {x: 5}; const receiver = Object.create(proto);
out(read(receiver));
// Defining descriptor sources materializes their map; direct holder caches
// must not read its dictionary index as a compact values array afterwards.
const descriptorSource = {x: {value: 40, enumerable: true}};
const descriptorReceiver = Object.create(descriptorSource);
function getDescriptor(o) { return o.x; }
out(getDescriptor(descriptorReceiver).value);
Object.defineProperties({}, descriptorSource);
out(getDescriptor(descriptorReceiver).value);
Object.freeze(proto); out(read(receiver));
const p = new Proxy({x: 51}, {get(t, k, r) { return Reflect.get(t, k, r) + 1; }});
Object.setPrototypeOf(receiver, p); out(read(receiver));
Object.setPrototypeOf(receiver, proto); out(read(receiver));
const getters = {get x() { return this.y; }};
const g1 = Object.create(getters); g1.y = 61;
const g2 = Object.create(getters); g2.y = 62;
out(read(g1), read(g2), read(g1));
// Unrelated watched prototype changes conservatively invalidate the epoch.
const other = Object.create({x: 1}); read(other);
Object.getPrototypeOf(other).extra = 1;
out(read(g2), read(receiver), call(a));
const deep = [];
let parent = {x: 71};
for (let i = 0; i < 20; i++) { parent = Object.create(parent); deep.push(parent); }
for (let i = 0; i < 10; i++) read(parent);
out(read(parent)); deep[8].x = 81; out(read(parent));
delete deep[8].x; out(read(parent));
