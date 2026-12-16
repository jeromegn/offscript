// Own reads at different slots across four layouts, missing reads on Arrays,
// RegExps and functions, Function.prototype method reads, and invalidation by
// prototype changes, accessors and later own properties.
function slot(i) {
  switch (i & 3) {
    case 0: return { children: "a" + i };
    case 1: return { x: 1, children: "b" + i };
    case 2: return { x: 1, y: 2, children: "c" + i };
    default: return { x: 1, y: 2, z: 3, children: "d" + i };
  }
}
function readChildren(o) { return o.children; }
let out = [];
for (let i = 0; i < 64; i++) out.push(readChildren(slot(i)));
console.log(out.slice(0, 8).join(","), out.slice(60).join(","));

// A fifth layout, an inherited value and an accessor at the same site.
const proto = { children: "inherited" };
const fifth = Object.create(proto);
console.log(readChildren(fifth));
proto.children = "changed";
console.log(readChildren(fifth));
Object.defineProperty(proto, "children", { get() { return "getter"; }, configurable: true });
console.log(readChildren(fifth), readChildren(slot(2)));

// Missing reads that later appear: own, then on Object.prototype.
function readMissing(o) { return o.dangerouslySetInnerHTML; }
const missing = [slot(0), slot(1), slot(2), slot(3)];
let undef = 0;
for (let i = 0; i < 40; i++) if (readMissing(missing[i & 3]) === undefined) undef++;
console.log("undefined", undef);
missing[2].dangerouslySetInnerHTML = "own";
console.log(missing.map(readMissing).join(","));
Object.prototype.dangerouslySetInnerHTML = "object-proto";
console.log(missing.map(readMissing).join(","));
delete Object.prototype.dangerouslySetInnerHTML;
console.log(missing.map(readMissing).join(","));

// `value.peek` on Arrays at a site that also sees objects.
function peek(v) { return typeof v.peek; }
const values = [[1], { peek() {} }, [2, 3], "s"];
let kinds = [];
for (let i = 0; i < 32; i++) kinds.push(peek(values[i & 3]));
console.log(kinds.slice(0, 4).join(","));
Array.prototype.peek = function () {};
console.log(values.map(peek).join(","));
delete Array.prototype.peek;
const named = [1]; named.peek = 5;
console.log(values.map(peek).join(","), peek(named));

// RegExp method reads, then an own shadowing `test`.
function testOf(re) { return re.test; }
const res = [/a/, /b/g, /c/i, /d/y];
let same = 0;
for (let i = 0; i < 32; i++) if (testOf(res[i & 3]) === RegExp.prototype.test) same++;
console.log("regexp test", same);
res[1].test = "shadow";
console.log(res.map(r => typeof testOf(r)).join(","));
const originalTest = RegExp.prototype.test;
RegExp.prototype.test = function () { return "patched"; };
const patched = [res[0].test("x"), res[1].test];
RegExp.prototype.test = originalTest;
console.log(patched.join(","), res[2].test("C"));

// Function components: missing static reads, then assigned ones.
function A() {} const B = () => 1; function C() {} class D {}
const components = [A, B, C, D];
function defaults(f) { return [f.defaultProps, f.contextType]; }
let missingStatic = 0;
for (let i = 0; i < 40; i++) { const [p, c] = defaults(components[i & 3]); if (p === undefined && c === undefined) missingStatic++; }
console.log("missing statics", missingStatic);
C.defaultProps = { size: 2 };
D.contextType = "ctx";
console.log(components.map(f => JSON.stringify(defaults(f))).join(" "));
Function.prototype.defaultProps = "from-function-proto";
console.log(components.map(f => defaults(f)[0] && typeof defaults(f)[0]).join(","));
delete Function.prototype.defaultProps;
Object.prototype.contextType = "from-object-proto";
console.log(components.map(f => defaults(f)[1]).join(","));
delete Object.prototype.contextType;
Object.setPrototypeOf(A, { defaultProps: "custom-proto" });
console.log(defaults(A)[0], defaults(B)[0]);

// `.call` / `.apply` reads, an own `call`, then a patched Function.prototype.
function callOf(f) { return f.call; }
const callers = [function () {}, () => 2, class {}, async function () {}];
let calls = 0;
for (let i = 0; i < 40; i++) if (callOf(callers[i & 3]) === Function.prototype.call) calls++;
console.log("call", calls, (function (x) { return this.v + x; }).call({ v: 1 }, 2));
callers[1].call = "own-call";
console.log(callers.map(f => typeof callOf(f)).join(","));
const originalCall = Function.prototype.call;
const seen = [];
Object.defineProperty(Function.prototype, "call", { value: "patched-call", writable: true, configurable: true });
seen.push(callOf(callers[0]), callOf(callers[1]));
Object.defineProperty(Function.prototype, "call", { get() { return "getter-call"; }, configurable: true });
seen.push(callOf(callers[0]));
Object.defineProperty(Function.prototype, "call", { value: originalCall, writable: true, configurable: true });
seen.push(callOf(callers[3]) === originalCall);
console.log(seen.join(","));

// A self-recursive reader of many layouts.
function walk(node, depth) {
  if (!node) return depth;
  const own = node.kind + (node.extra === undefined ? "" : node.extra);
  return own.length + walk(node.next, depth + 1);
}
let list = null;
for (let i = 0; i < 20; i++) list = i % 3 === 0 ? { kind: "k" + i, next: list } : i % 3 === 1 ? { extra: i, kind: "j", next: list } : { a: 1, b: 2, kind: "m", next: list, extra: "e" };
console.log("walk", walk(list, 0));
