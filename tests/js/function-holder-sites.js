// Inherited reads on Function receivers through the holder's hint (mark -7
// in the read site's cell): Function.prototype methods, class statics, and
// every change that must not leave a stale value.
const out = [];
function id(x) { return x; }
function readCall(f) { return f.call; }
function readApply(f) { return f.apply; }
function readX(f) { return f.x; }
function readHas(f) { return f.hasOwnProperty; }
function use(f, i) { return f.call(null, i) + f.apply(null, [i]); }

for (let i = 0; i < 5; i++) out.push(use(id, i));
out.push(readCall(id) === Function.prototype.call, readApply(id) === Function.prototype.apply);
out.push(readHas(id) === Object.prototype.hasOwnProperty, readHas(id) === Object.prototype.hasOwnProperty);

// Own property shadows the inherited one.
const own = function () {};
own.call = "own";
out.push(readCall(own), readCall(id) === Function.prototype.call);

// Replace, then make it an accessor, then delete.
const saved = Function.prototype.call;
Function.prototype.call = function () { return "replaced"; };
out.push(readCall(id)(), use.length);
Object.defineProperty(Function.prototype, "call", { get() { return this === id ? "getter-id" : "getter"; }, configurable: true });
out.push(readCall(id), readCall(own));
delete Function.prototype.call;
out.push(readCall(id), readCall(function () {}));
Object.defineProperty(Function.prototype, "call", { value: saved, writable: true, configurable: true });
out.push(readCall(id) === saved);

// Added to Function.prototype after a site missed it.
for (let i = 0; i < 3; i++) out.push(readX(id));
Function.prototype.x = 42;
out.push(readX(id));
Function.prototype.x = 43;
out.push(readX(id));
delete Function.prototype.x;
out.push(readX(id));

// A different Function holder, then an Object holder.
const fp = function () {};
fp.x = "fp";
const g = function () {};
Object.setPrototypeOf(g, fp);
out.push(readX(g), readX(g), typeof readCall(g));
Object.setPrototypeOf(g, { x: "object" });
out.push(readX(g), typeof readCall(g));
Object.setPrototypeOf(g, null);
out.push(readX(g), typeof readCall(g));

// Class statics inherit through a Function holder; accessors see the receiver.
class A { static m() { return "A.m " + this.name; } static get who() { return this.name; } }
class B extends A {}
class C extends A { static m() { return "C.m"; } }
function callM(k) { return k.m(); }
function who(k) { return k.who; }
for (const k of [B, C, B, A]) out.push(callM(k), who(k));
A.m = function () { return "A.m2"; };
out.push(callM(B));

// A Proxy function holder.
const p = new Proxy(function () {}, { get(t, key) { return key === "x" ? "proxied" : Reflect.get(t, key); } });
const h = function () {};
Object.setPrototypeOf(h, p);
out.push(readX(h), readX(h));
print(out.join(","));
