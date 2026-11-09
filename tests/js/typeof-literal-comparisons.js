// `typeof x === "kind"` compiles to a kind test; every form must keep the
// string comparison's result, operand evaluation and errors.
const out = [];
const values = [undefined, null, true, 0, -0, NaN, 1.5, "", "s", Symbol("y"), 10n, {}, [], function () {}, class {}, new Proxy({}, {}), new Proxy(function () {}, {}), new Date(0), /r/];
const kinds = ["undefined", "object", "boolean", "number", "string", "function", "symbol", "bigint", "Object", "", "nope"];
for (const v of values) {
  const row = [];
  if (typeof v === "undefined") row.push("u");
  if (typeof v === "object") row.push("o");
  if (typeof v == "boolean") row.push("b");
  if ("number" === typeof v) row.push("n");
  if ("string" == typeof v) row.push("s");
  if (typeof v !== "function") row.push("!f"); else row.push("f");
  if (typeof v != "symbol") row.push("!y");
  if (typeof (v) === "bigint") row.push("g");
  if (typeof v === "Object" || typeof v === "" || typeof v === "nope") row.push("BAD");
  if (typeof v !== "nope") row.push("ok");
  out.push(row.join(""));
  out.push(kinds.filter((k) => typeof v === k).join("|"));
}
out.push(typeof undeclaredName === "undefined", typeof undeclaredName !== "undefined");
let calls = 0;
function f() { calls++; return 1; }
out.push(typeof f() === "number", "number" === typeof f(), calls);
out.push((typeof f) === "function", typeof typeof f === "string");
try { out.push(typeof tdz === "undefined"); let tdz = 1; } catch (e) { out.push(e.constructor.name); }
const o = { get p() { calls++; return "x"; } };
out.push(typeof o.p === "string", calls);
print(out.join(","));
