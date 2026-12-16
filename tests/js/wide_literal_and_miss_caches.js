// Wide (>6 key) object literals share a cached shape; misses on RegExp,
// Function and Array receivers take guarded negative fast paths.
function vnode(type, props, key) {
  return { type, props, key, ref: null, __k: null, __: null, __b: 0, __e: null, __d: void 0, __c: null, constructor: void 0, __v: 1, __i: -1, __u: 0 };
}
for (let i = 0; i < 3; i++) {
  const v = vnode("div", { i }, i);
  console.log(Object.keys(v).join(","), v.props.i, v.key, "constructor" in v, v.constructor);
}
const a = vnode(1), b = vnode(2);
a.extra = 1;
b.type = 9;
delete b.ref;
console.log(JSON.stringify(a), JSON.stringify(b), Object.getPrototypeOf(a) === Object.prototype);
function protoLit(x) { return { __proto__: null, a: x, b: 2, c: 3, d: 4, e: 5, f: 6, g: 7 }; }
for (let i = 0; i < 2; i++) { const p = protoLit(i); console.log(Object.getPrototypeOf(p), Object.keys(p).join(","), p.a); }
function dup(x) { return { a: 1, b: 2, c: 3, d: 4, e: 5, f: 6, g: 7, a: x }; }
for (let i = 0; i < 2; i++) console.log(JSON.stringify(dup(i)));
function getter(x) { return { a: 1, b: 2, c: 3, d: 4, e: 5, f: 6, get g() { return x; } }; }
for (let i = 0; i < 2; i++) console.log(getter(i).g, JSON.stringify(Object.getOwnPropertyDescriptor(getter(i), "a")));

// RegExp method reads after lastIndex changes and prototype overrides.
const re = /a/g;
function probe(r, s) { return r.test(s); }
for (let i = 0; i < 4; i++) console.log(probe(re, "aa"), re.lastIndex);
const original = RegExp.prototype.test;
RegExp.prototype.test = function () { return "patched"; };
console.log(probe(re, "aa"));
RegExp.prototype.test = original;
console.log(probe(re, "aa"));
re.test = () => "own";
console.log(probe(re, "aa"));
delete re.test;
Object.defineProperty(RegExp.prototype, "flagsX", { get() { return "getter"; }, configurable: true });
function flagsX(r) { return r.flagsX; }
console.log(flagsX(/b/), flagsX(/c/));

// Function receivers missing a name.
function Comp() {}
function contextType(f) { return f.contextType; }
for (let i = 0; i < 3; i++) console.log(contextType(Comp));
Function.prototype.contextType = "fp";
console.log(contextType(Comp));
delete Function.prototype.contextType;
console.log(contextType(Comp));
Object.prototype.contextType = "op";
console.log(contextType(Comp));
delete Object.prototype.contextType;
console.log(contextType(Comp));
Comp.contextType = "own";
console.log(contextType(Comp));
class Base {}
Base.contextType = "inherited";
class Derived extends Base {}
console.log(contextType(Derived), contextType(class {}));
const bound = Comp.bind(null);
console.log(contextType(bound), contextType(new Proxy(Comp, { get: (t, k) => k === "contextType" ? "proxy" : t[k] })));

// Array receivers missing a name.
function peek(v) { return v.peek; }
for (let i = 0; i < 3; i++) console.log(peek([1, 2]), peek([]));
Array.prototype.peek = "ap";
console.log(peek([1]));
delete Array.prototype.peek;
console.log(peek([1]));
Object.prototype.peek = "op";
console.log(peek([1]));
delete Object.prototype.peek;
const own = [1]; own.peek = "own";
console.log(peek(own), peek([1]), [5].length, [5][0]);

// for-in copies reading the enumerated key from objects of other shapes.
function copy(src, other) { const out = {}; for (const k in src) out[k] = other[k]; return out; }
const shapes = [{ children: 1, x: 2 }, { y: 0, children: 3 }, { x: 4, y: 5, children: 6 }];
for (const s of shapes) console.log(JSON.stringify(copy(shapes[0], s)));
const dict = { children: "d" }; for (let i = 0; i < 40; i++) dict["k" + i] = i; delete dict.k0;
console.log(JSON.stringify(copy(shapes[0], dict)));
const acc = { get children() { return "getter"; }, x: 1 };
console.log(JSON.stringify(copy(shapes[0], acc)));
console.log("class" in { class: 1 }, "className" in { class: 1 }, "toString" in {});
