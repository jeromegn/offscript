import { render, shadow, replaced, arrays, valid } from "./b.js";
import { h, count, bump, isArr, add } from "./a.js";
// Calls through minified names that several modules define, imports under
// other names, an anonymous function assigned at top level, and aliases of
// Array.isArray, including Proxies and a revoked one.
const vnode = (type) => ({ type, constructor: undefined });
console.log(render([vnode("a"), [vnode("b"), { kind: 1, n: 4 }], "t", 7]));
console.log(shadow((v) => "T" + v, (v) => "n" + v, (v) => "k" + v));
console.log(replaced([1]));
const revocable = Proxy.revocable([], {});
revocable.revoke();
console.log(arrays([[], new Proxy([], {}), new Proxy({}, {}), {}, "s", null, revocable.proxy]));
console.log(valid(vnode("x")), valid({}), valid(null), valid({ get constructor() { throw new Error("boom"); } }));
let total = 0;
for (let i = 0; i < 300; i++) { total += h([i, i]) + h(i); bump(); }
console.log(total, count(), isArr(Array.prototype), add("x", 1));

// The alias initializer itself may have read a replacement. Keep its
// receiver and evaluate the argument exactly once on the generic path.
const original = Array.isArray;
let events = "";
Array.isArray = function (value) {
  if (this !== undefined || arguments.length !== 1) throw new Error("alias receiver");
  events += "call";
  return value;
};
const alias = Array.isArray;
Array.isArray = original;
function invoke() { return alias((events += "argument ", 19)); }
if (invoke() !== 19 || events !== "argument call") throw new Error("alias effects");

// A direct recursive eight-slot call has no post-call mutation until
// control returns. Rebinding the outer name must select the new callee.
function visit(n, a, b, c, d, e, f, g) {
  if (!n) return [a, b, c, d, e, f, g];
  const values = visit(n - 1, a + 1, b + 2, c + 3, d + 4, e + 5, f + 6, g + 7);
  return values;
}
function run() { return visit(4, 0, 0, 0, 0, 0, 0, 0); }
if (run().join() !== "4,8,12,16,20,24,28") throw new Error("wide recursion");
visit = function (...args) {
  if (this !== undefined) throw new Error("wide receiver");
  return args;
};
if (run().join() !== "4,0,0,0,0,0,0,0") throw new Error("wide fallback");
