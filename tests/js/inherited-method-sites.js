// Method calls cache the holder found on the receiver's direct prototype.
const out = [];
class P { constructor(x) { this.x = x; } get() { return this.x; } }
function callAll(objects) { let s = ""; for (const o of objects) s += o.get() + ","; return s; }
const a = new P(1), b = new P(2);
out.push(callAll([a, b, a]));
P.prototype.get = function () { return "replaced" + this.x; };
out.push(callAll([a, b]));
b.get = function () { return "own"; };
out.push(callAll([a, b]));
delete P.prototype.get;
out.push(callAll([b]), (() => { try { return a.get(); } catch (e) { return e.constructor.name; } })());
Object.defineProperty(P.prototype, "get", { get() { const x = this.x; return () => "getter" + x; }, configurable: true });
out.push(callAll([a]));
Object.defineProperty(P.prototype, "get", { value: function () { return "data" + this.x; }, configurable: true, writable: true });
out.push(callAll([a, a]));
const literalProto = { get() { return "lit" + this.x; } };
const c = Object.create(literalProto); c.x = 3;
const d = Object.create(literalProto); d.x = 4;
out.push(callAll([c, d, c]));
literalProto.get = function () { return "lit2" + this.x; };
out.push(callAll([c, d]));
Object.setPrototypeOf(c, { get() { return "swapped" + this.x; } });
out.push(callAll([c, d]));
const proxied = Object.create(new Proxy({ get() { return "proxy"; } }, {}));
proxied.x = 5;
out.push(callAll([proxied, proxied]));
class Q extends P { get() { return "Q" + super.get(); } }
const q = new Q(6);
out.push(callAll([q, a, q]));
function F(x) { this.x = x; }
F.prototype.get = function () { return "F" + this.x; };
const fs = [new F(7), new F(8)];
out.push(callAll(fs));
fs[0].y = 1; // a different receiver shape
out.push(callAll(fs));
print(out.join(" | "));
