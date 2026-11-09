// `o.length` sites take their own entries (an Array's or a string's length
// without the Object paths); every other receiver keeps the read's result.
const out = [];
function len(o) { return o.length; }
function lenPlus(o) { return o.length + 1; }
function lenLess(o, i) { return i < o.length; }
function args() { return arguments.length + len(arguments); }
const rope = "ab" + String(Math.random() > 2 ? "x" : "cd");
const receivers = [
  [], [1, 2, 3], new Array(7), "", "abc", rope, "\u{1F600}",
  new String("wrapped"), new Uint8Array(5), new Float64Array(3),
  { length: 4 }, { length: "9" }, { length: undefined }, {},
  { get length() { return 11; } }, Object.create({ length: 12 }),
  function (a, b) {}, (x) => x, class { constructor(a, b, c) {} },
  new Proxy([1, 2], {}), new Proxy({}, { get: (t, k) => k === "length" ? 13 : undefined }),
  5, true, Symbol("s"),
];
for (let round = 0; round < 2; round++) {
  for (const r of receivers) out.push(String(len(r)) + "/" + String(lenPlus(r)) + "/" + lenLess(r, 2));
}
const grow = [1];
for (let i = 0; i < 4; i++) { grow.push(i); out.push(len(grow), lenPlus(grow)); }
grow.length = 1;
out.push(len(grow));
const sparse = [];
sparse[100] = 1;
out.push(len(sparse), lenPlus(sparse));
out.push(args(1, 2, 3), args());
Object.prototype.length = -1;
out.push(len("abc"), len(new String("ab")), len({}), len(5));
delete Object.prototype.length;
Array.prototype.length = 99;
out.push(len([1]));
for (const bad of [null, undefined]) {
  try { len(bad); out.push("no throw"); } catch (e) { out.push(e.constructor.name); }
  try { lenPlus(bad); out.push("no throw"); } catch (e) { out.push(e.constructor.name); }
}
let total = 0;
const list = [1, 2, 3, 4];
for (let i = 0; i < list.length; i++) total += list[i] * "xy".length;
out.push(total);
print(out.join(","));
