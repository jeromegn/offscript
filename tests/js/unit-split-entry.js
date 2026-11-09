// Split reads (`o.x` feeding arithmetic) in small functions take the unit's
// own entry: own hits, dictionaries, non-Number values, other receivers.
function sum(o, i) { return o.x + i; }
function len(s, i) { return s.length + i; }
const results = [];
const plain = { x: 1, y: 2 };
const dict = { x: 5 };
for (let i = 0; i < 40; i++) dict["k" + i] = i;
delete dict.k3;
const getter = { get x() { return 7; } };
const inherited = Object.create({ x: 11 });
const wrong = { a: 0, x: 3 };
const values = [plain, dict, getter, inherited, wrong, { x: "s" }, { x: undefined }, { x: null },
  { x: true }, { x: { valueOf() { return 13; } } }, { y: 1 }, "str", [1, 2], 4.5];
for (let round = 0; round < 3; round++) {
  for (const v of values) results.push(String(sum(v, 1)));
  plain.x++;
  dict.x += 2;
}
for (const s of ["abc", [1, 2, 3], { length: 9 }, { length: "z" }]) results.push(String(len(s, 1)));
Object.defineProperty(plain, "x", { get() { return 100; } });
results.push(String(sum(plain, 1)));
print(results.join(","));
