// `&` and `|` of small integers, and everything the entries leave to the
// complete operations.
const values = [
  0, -0, 1, -1, 2, 8, 255, 1.5, -1.5, 0.5, -0.5, 536870911, -536870912, 536870912, -536870913,
  1073741823, -1073741824, 1073741824, 2147483647, -2147483648, 2147483648, 4294967295, 4294967296,
  1e21, -1e21, NaN, Infinity, -Infinity, "7", " 0x1f ", "x", "", null, undefined, true, false,
  { valueOf: () => 6 }, { toString: () => "12" }, [], [3], [3, 4],
];
const and = (a, b) => a & b;
const or = (a, b) => a | b;
let hash = 0;
for (const a of values) {
  const row = [];
  for (const b of values) {
    const x = and(a, b), y = or(a, b);
    if (Object.is(x, -0) || Object.is(y, -0)) throw new Error("negative zero");
    row.push(x, y);
    hash = (Math.imul(hash, 31) + x + Math.imul(y, 7)) | 0;
  }
  console.log(row.join(" "));
}
console.log(hash);
console.log(and(5n, 3n), or(5n, 3n), and(-1n, 1n << 70n), or(-8n, 1n));
for (const [a, b] of [[1n, 1], [1, 1n], [Symbol("s"), 1], [1, Symbol("s")]]) {
  for (const operation of [and, or]) {
    try {
      console.log(operation(a, b));
    } catch (error) {
      console.log(error.name);
    }
  }
}
// Operand conversions run once, in order, before the operation.
const order = [];
const traced = (name, value) => ({ valueOf() { order.push(name); return value; } });
console.log(and(traced("a", 6), traced("b", 3)), or(traced("c", 6), 1), and(2, traced("d", 3)), order.join());
// Flag sets as streams keep them.
let flags = 0;
for (let i = 0; i < 40000; i++) {
  flags = or(flags, 1 << i % 30);
  if (and(flags, 1 << (i * 7) % 30) === 0) flags = 0;
}
console.log(flags);
