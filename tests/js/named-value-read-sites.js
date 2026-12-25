// Read cells of optional links and object patterns, own reads of functions
// through the cell's hint, and typed array accessors through their record:
// one site sees every receiver, and no change may leave a stale value.
let checks = 0;
function same(actual, expected, what) {
  checks++;
  if (!Object.is(actual, expected)) throw new Error(what + ": " + String(actual) + " instead of " + String(expected));
}
function throwsTypeError(run, what) {
  checks++;
  try { run(); } catch (error) { if (error instanceof TypeError) return; throw error; }
  throw new Error(what + " did not throw");
}

// One optional and one pattern site for each name.
function optional(o) { return o?.value; }
function pattern(o) { const { value } = o; return value; }
function parameter({ value }) { return value; }
function assigned(o) { let value; ({ value } = o); return value; }
function fallback({ value = "default" }) { return value; }
const readers = [optional, pattern, parameter, assigned];
function all(o, expected, what) {
  for (let i = 0; i < 3; i++) for (const read of readers) same(read(o), expected, what + " " + read.name);
}

all({ value: 1 }, 1, "own");
all({ a: 0, value: 2 }, 2, "second shape");
all({ a: 0, b: 0, value: 3 }, 3, "third shape");
all({ a: 0, b: 0, c: 0, value: 4 }, 4, "fourth shape");
all({ a: 0, b: 0, c: 0, d: 0, value: 5 }, 5, "fifth shape");
all({ a: 0 }, undefined, "absent");
all(Object.create(null), undefined, "no prototype");
all("text", undefined, "string");
all(7, undefined, "number");
all(true, undefined, "boolean");
all(Symbol("s"), undefined, "symbol");
all([1, 2], undefined, "array");
all(function () {}, undefined, "function");
all(new Map([["value", 1]]), undefined, "map");
all(new Uint8Array(4), undefined, "typed array");
same(fallback({}), "default", "default of an absent name");
same(fallback({ value: null }), null, "null has no default");
same(fallback({ value: undefined }), "default", "default of undefined");

// Nullish receivers.
same(optional(null), undefined, "optional null");
same(optional(undefined), undefined, "optional undefined");
for (const read of [pattern, parameter, assigned]) {
  throwsTypeError(() => read(null), read.name + " null");
  throwsTypeError(() => read(undefined), read.name + " undefined");
}

// A name added to, replaced on and removed from a prototype.
const proto = {}, middle = Object.create(proto), leaf = Object.create(middle);
all(leaf, undefined, "absent chain");
proto.value = "far";
all(leaf, "far", "added");
proto.value = "again";
all(leaf, "again", "replaced");
middle.value = "near";
all(leaf, "near", "shadowed");
delete middle.value;
all(leaf, "again", "unshadowed");
Object.defineProperty(proto, "value", { get() { return this === leaf ? "leaf" : "other"; }, configurable: true });
all(leaf, "leaf", "getter receiver");
all(middle, "other", "other receiver");
Object.setPrototypeOf(middle, null);
all(leaf, undefined, "prototype removed");
Object.prototype.value = "root";
all({}, "root", "Object.prototype");
all(9, "root", "number from Object.prototype");
delete Object.prototype.value;
all({}, undefined, "removed from Object.prototype");

// Own accessors run once for each read, in pattern order.
let calls = 0;
const counting = { get value() { return ++calls; } };
same(optional(counting), 1, "getter 1");
same(pattern(counting), 2, "getter 2");
same(optional(counting), 3, "getter 3");
const order = [];
const { second, first } = { get first() { order.push("first"); return 1; }, get second() { order.push("second"); return 2; } };
same(order.join() + first + second, "second,first12", "pattern order");

// A dictionary receiver, and deletion.
const wide = {};
for (let i = 0; i < 100; i++) wide["k" + i] = i;
wide.value = "wide";
all(wide, "wide", "dictionary");
delete wide.value;
all(wide, undefined, "deleted");

// Proxies: the trap sees the name and the proxy, invariants hold, and a
// revoked one throws. Through the ordinary site too.
function plain(o) { return o.value; }
const seen = [];
const target = { value: "target" };
const trapped = new Proxy(target, { get(t, key, receiver) { seen.push(key, receiver === trapped); return "trap:" + Reflect.get(t, key); } });
for (const read of [plain, ...readers]) same(read(trapped), "trap:target", "trap " + read.name);
same(seen.join(), "value,true,value,true,value,true,value,true,value,true", "trap arguments");
const transparent = new Proxy({ get value() { return this === transparent; } }, {});
for (const read of [plain, ...readers]) same(read(transparent), true, "transparent " + read.name);
same(plain(new Proxy(Object.create({ value: "inherited" }), {})), "inherited", "inherited through a proxy");
same(plain(Object.create(trapped)), "trap:target", "proxy in the chain");
const lying = new Proxy(Object.freeze({ value: 1 }), { get() { return 2; } });
for (const read of [plain, ...readers]) throwsTypeError(() => read(lying), "invariant " + read.name);
const revocable = Proxy.revocable({ value: 1 }, {});
same(plain(revocable.proxy), 1, "before revocation");
revocable.revoke();
for (const read of [plain, ...readers]) throwsTypeError(() => read(revocable.proxy), "revoked " + read.name);

// Own properties of functions at one site, by the cell's hint.
function member(f) { return f.member; }
function prototypeOf(f) { return f.prototype; }
function make(...names) { const f = function () {}; for (const name of names) f[name] = name; return f; }
const one = make("member"), two = make("x", "member"), many = make(...Array.from({ length: 80 }, (_, i) => "m" + i), "member");
for (let i = 0; i < 4; i++) {
  same(member(one), "member", "static");
  same(member(two), "member", "static at another slot");
  same(member(many), "member", "static of a large function");
  same(member(make("x")), undefined, "no static");
}
one.member = "changed";
same(member(one), "changed", "static replaced");
Object.defineProperty(one, "member", { get() { return this === one ? "getter" : "wrong receiver"; }, configurable: true });
same(member(one), "getter", "static accessor");
same(member(two), "member", "other function after an accessor");
delete one.member;
same(member(one), undefined, "static deleted");
Function.prototype.member = "inherited";
same(member(one), "inherited", "static from Function.prototype");
same(member(two), "member", "own static shadows");
delete Function.prototype.member;
same(member(one), undefined, "removed from Function.prototype");
class Base { static member = "base"; }
class Derived extends Base {}
for (let i = 0; i < 3; i++) { same(member(Base), "base", "class static"); same(member(Derived), "base", "inherited static"); }
Derived.member = "derived";
same(member(Derived), "derived", "own class static");
same(member(Base), "base", "base unchanged");
for (let i = 0; i < 3; i++) {
  same(prototypeOf(Base), Object.getPrototypeOf(new Base()), "prototype");
  same(prototypeOf(() => 1), undefined, "arrow prototype");
}
const replaced = {};
two.prototype = replaced;
same(prototypeOf(two), replaced, "prototype replaced");
const proxied = new Proxy(two, { get: (t, key) => "trap " + String(key) });
same(member(proxied), "trap member", "function proxy");

// Typed array accessors at one site for each name.
function byteLength(o) { return o.byteLength; }
function byteOffset(o) { return o.byteOffset; }
function buffer(o) { return o.buffer; }
class Bytes extends Uint8Array {}
const storage = new ArrayBuffer(32);
for (let i = 0; i < 4; i++) {
  for (const [view, size, offset] of [
    [new Uint8Array(storage, 4, 5), 5, 4], [new Bytes(storage, 8), 24, 8], [new Float64Array(storage, 8, 2), 16, 8],
    [new Uint16Array(storage, 2, 3), 6, 2], [new DataView(storage, 3, 7), 7, 3], [new Uint8Array(storage, 0, 0), 0, 0],
  ]) {
    same(byteLength(view), size, "byteLength");
    same(byteOffset(view), offset, "byteOffset");
    same(buffer(view), storage, "buffer");
  }
  same(byteLength(storage), 32, "ArrayBuffer byteLength");
  same(byteLength({ byteLength: "own" }), "own", "plain byteLength");
  same(byteLength({ z: 1, byteLength: "own 2" }), "own 2", "plain byteLength, second shape");
  same(byteLength("text"), undefined, "string byteLength");
}

// A direct accessor on DataView.prototype cannot prove that a typed
// array with that same prototype inherits the TypedArray getter.
function mixedSize(o) { return o.byteLength; }
const direct = DataView.prototype;
const previous = Object.getPrototypeOf(direct);
const disguised = new Uint8Array(storage);
try {
  Object.setPrototypeOf(direct, Object.getPrototypeOf(Uint8Array.prototype));
  Object.setPrototypeOf(disguised, direct);
  same(mixedSize(new DataView(storage)), 32, "direct accessor");
  throwsTypeError(() => mixedSize(disguised), "DataView getter on a typed array");
} finally {
  Object.setPrototypeOf(direct, previous);
}

// A site that has only seen views, then every way to change the answer.
function size(o) { return o.byteLength; }
const view = new Uint8Array(6), bytes = new Bytes(7);
for (let i = 0; i < 4; i++) same(size(view), 6, "recorded");
same(size(bytes), 7, "subclass");
same(size(view), 6, "back");
Object.defineProperty(view, "byteLength", { value: "own", configurable: true });
same(size(view), "own", "own property of a view");
delete view.byteLength;
same(size(view), 6, "own property deleted");
for (let i = 0; i < 3; i++) same(size(bytes), 7, "subclass recorded");
Object.defineProperty(Bytes.prototype, "byteLength", { get() { return this === bytes ? "subclass" : "wrong"; }, configurable: true });
same(size(bytes), "subclass", "shadowed by the subclass");
delete Bytes.prototype.byteLength;
same(size(bytes), 7, "unshadowed");
const typed = Object.getPrototypeOf(Uint8Array.prototype);
const intrinsic = Object.getOwnPropertyDescriptor(typed, "byteLength");
for (let i = 0; i < 3; i++) same(size(view), 6, "before redefinition");
Object.defineProperty(typed, "byteLength", { get() { return this === view ? "redefined" : "wrong"; }, configurable: true });
same(size(view), "redefined", "redefined");
Object.defineProperty(typed, "byteLength", intrinsic);
for (let i = 0; i < 3; i++) same(size(view), 6, "restored");
const saved = Object.getPrototypeOf(view);
Object.setPrototypeOf(view, { byteLength: "moved" });
same(size(view), "moved", "prototype changed");
Object.setPrototypeOf(view, saved);
same(size(view), 6, "prototype restored");
throwsTypeError(() => size(Object.create(view)), "receiver that is no view");

// Live lengths: resizable and detached buffers.
const resizable = new ArrayBuffer(8, { maxByteLength: 16 });
const tracking = new Uint16Array(resizable), fixed = new Uint8Array(resizable, 4, 4);
for (let i = 0; i < 3; i++) { same(size(tracking), 8, "tracking"); same(size(fixed), 4, "fixed"); }
resizable.resize(12);
same(size(tracking), 12, "grown");
resizable.resize(6);
same(size(tracking), 6, "shrunk");
same(size(fixed), 0, "out of bounds");
same(byteOffset(fixed), 0, "offset out of bounds");
resizable.resize(8);
same(size(fixed), 4, "in bounds again");
same(byteOffset(fixed), 4, "offset in bounds again");
const moved = new Uint8Array(new ArrayBuffer(4), 1);
const original = buffer(moved);
same(size(moved), 3, "attached");
original.transfer();
same(size(moved), 0, "detached");
same(byteOffset(moved), 0, "detached offset");
same(buffer(moved), original, "detached buffer");

// The same cell afterwards serves plain receivers of several shapes.
for (let i = 0; i < 6; i++) {
  same(size({ byteLength: i }), i, "plain after views");
  same(size({ y: 0, byteLength: i }), i, "second plain shape after views");
  same(size(bytes), 7, "views after plain");
}
// The two reads can share a receiver guard. A new shape may keep both
// slots, move just the second, or turn the first into an observable read.
function pair({ left, right }) { return left + "/" + right; }
for (let i = 0; i < 32; i++) {
  same(pair({ ["tag" + i]: 0, left: i, right: i + 1 }), i + "/" + (i + 1), "compatible slots");
}
same(pair({ tag: 0, left: 1, other: 2, right: 3 }), "1/3", "moved second slot");
same(pair({ tag: 0, left: 1 }), "1/undefined", "shorter shape");
same(pair({ __proto__: { right: 5 }, tag: 0, left: 1 }), "1/5", "inherited second");
let gets = 0;
const changing = { tag: 0, get left() { gets++; this.right++; return 9; }, right: 4 };
same(pair(changing), "9/5", "first getter changes second");
same(gets, 1, "no replay");
same(pair({ tag: 0, left: 3, right: 2 }), "3/2", "data again");
print("ok " + checks);
