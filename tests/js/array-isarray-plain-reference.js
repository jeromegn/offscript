// Array.isArray through a plain reference takes its scalar body's early
// answers (call_arguments::is_array_entry) for Arrays and non-objects; the
// rest (Proxies, Array.prototype, functions, construction) as before.
const isArray = Array.isArray;
const out = [];
const values = [[], [1, 2], new Array(3), {}, null, undefined, 0, "x", Symbol("s"), 1n,
  function () {}, class {}, Array.prototype, Object.create(Array.prototype),
  new Proxy([], {}), new Proxy({}, {}), new Proxy(new Proxy([], {}), {}),
  new Proxy(function () {}, {}), arguments_of(1, 2), new Uint8Array(2)];
function arguments_of() { return arguments; }
for (let round = 0; round < 3; round++) {
  out.push(values.map((value) => (isArray(value) ? 1 : 0)).join(""));
}
out.push(isArray(), isArray([], {}), isArray.call(null, []), [[]].map(isArray).join());
const revocable = Proxy.revocable([], {});
revocable.revoke();
try { isArray(revocable.proxy); out.push("no throw"); } catch (e) { out.push(e.constructor.name); }
try { new isArray([]); out.push("no throw"); } catch (e) { out.push(e.constructor.name); }
console.log(out.join("\n"));
