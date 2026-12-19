function same(actual, expected) {
  if (actual !== expected) throw new Error("split mismatch");
}
function values(actual, expected) {
  same(actual.length, expected.length);
  for (let i = 0; i < expected.length; i++) {
    same(actual[i], expected[i]);
    same(Object.hasOwn(actual, i), true);
  }
}
for (const separator of [".", "é", "\0", "λ"]) {
  for (const row of [
    [""], ["key"], ["", ""], ["name", ""], ["", "id"],
    ["seller", "title"], ["a", "", ""], ["x", "y", "z", "w"],
    ["ü", "ç"], ["α", "🚲"], ["begin".repeat(24), "end".repeat(16)]
  ]) {
    const input = ("prefix-" + row.join(separator) + "-suffix").slice(7, -7);
    values(input.split(separator), row);
    for (const limit of [0, 1, 2, 3, 8, 4294967297]) {
      values(input.split(separator, limit), row.slice(0, limit >>> 0));
    }
  }
}
for (const n of [14, 15, 16, 17, 32, 33, 129]) {
  const input = "x.".repeat(n) + "tail";
  const pieces = input.split(".");
  same(pieces.length, n + 1);
  same(pieces[n], "tail");
  same(pieces.join("."), input);
}
for (const key of ["name", "seller.id"]) {
  const first = key.split(".");
  const other = key.split(".");
  same(first === other, false);
  const n = first.length;
  first[0] = "changed";
  first.length = 3;
  for (let i = n; i < 3; i++) same(i in first, false);
  first.push("end");
  same(first[3], "end");
  same(other.join("."), key);
}
let order = "";
const input = { toString() { order += "T"; return "a.b.c"; } };
const separator = { toString() { order += "S"; return "."; } };
const limit = { valueOf() { order += "L"; return 2; } };
values(String.prototype.split.call(input, separator, limit), ["a", "b"]);
same(order, "TLS");
const protocol = { [Symbol.split](value, limit) { return [value, limit]; } };
values("text".split(protocol, 2), ["text", 2]);
console.log("ok");
