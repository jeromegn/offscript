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
