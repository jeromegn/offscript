// `==`, `!` and truthiness over the operands the whole program's fast
// paths decide (src/equality.rs) and those they leave to the general
// algorithm: nullish against everything, the same reference, Numbers
// (NaN, -0), Objects, both string forms, Booleans, BigInts and objects
// that convert.
const object = { valueOf() { return 7; } };
const other = {};
const fn = function () {};
const array = [1];
const symbol = Symbol("s");
const nan = NaN;
const built = ["ab", "c"].join("");
const values = [undefined, null, true, false, 0, -0, 1, 7, nan, Infinity, "", "0", "7", "abc", built,
  "1", object, other, fn, array, symbol, 0n, 7n, [], [7], new String("abc")];
const names = ["undefined", "null", "true", "false", "0", "-0", "1", "7", "NaN", "Infinity", "''", "'0'", "'7'",
  "'abc'", "built", "'1'", "object", "other", "fn", "array", "symbol", "0n", "7n", "[]", "[7]", "String(abc)"];
function loose(a, b) { return a == b; }
function notLoose(a, b) { return a != b; }
function not(a) { return !a; }
function truthy(a) { if (a) return 1; return 0; }
const rows = [];
for (let round = 0; round < 3; round++) {
  rows.length = 0;
  for (let i = 0; i < values.length; i++) {
    let row = names[i] + ":";
    for (let j = 0; j < values.length; j++) {
      const equal = loose(values[i], values[j]);
      if (equal === notLoose(values[i], values[j])) throw new Error("!= disagrees at " + i + "," + j);
      row += equal ? "1" : "0";
    }
    row += " !" + (not(values[i]) ? 1 : 0) + " if" + truthy(values[i]);
    rows.push(row);
  }
}
console.log(rows.join("\n"));
