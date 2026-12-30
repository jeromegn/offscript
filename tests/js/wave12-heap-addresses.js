// Fields and elements are addressed relative to the heap's base. Every kind of
// access, at small and large indices, must survive collections in between, and
// stores into old objects must keep young ones alive.
'use strict';
const out = [];
const old = { list: [], map: new Map(), nested: { a: [null, null, null] }, weak: new WeakMap(), text: '' };
const keys = [];
let garbage = 0;
function churn(n) {
  for (let i = 0; i < n; i++) garbage += [i, { i }, 'g' + i, [i, i + 0.5]].length;
}
churn(20000);
for (let round = 0; round < 40; round++) {
  const key = { round };
  keys.push(key);
  old.list.push({ round, half: round + 0.5, big: 2 ** 40 + round, name: 'n' + round });
  old.map.set('k' + round, [round, { deep: { round } }]);
  old.nested.a[round % 3] = { round, next: old.nested.a[(round + 1) % 3] };
  old.weak.set(key, { value: round * 3 });
  old.text += String.fromCharCode(97 + round % 26);
  churn(3000);
}
let sum = 0;
for (const item of old.list) sum += item.round + item.half * 2 + (item.big - 2 ** 40) + item.name.length;
out.push(sum);
let deep = 0;
for (const [key, [round, box]] of old.map) deep += key.length + round + box.deep.round;
out.push(deep, old.text);
let chain = 0;
for (let node = old.nested.a[0]; node; node = node.next) chain = chain * 3 % 100003 + node.round;
out.push(chain, keys.reduce((total, key) => total + old.weak.get(key).value, 0));

// Elements of every kind, at constant and computed indices, near and far.
function kinds(n) {
  const mixed = [], doubles = [], small = [];
  for (let i = 0; i < n; i++) { mixed.push(i % 2 ? 's' + i : { i }); doubles.push(i / 4); small.push(i); }
  const views = [Int8Array, Uint16Array, Int32Array, Float32Array, Float64Array, BigInt64Array]
    .map((View) => { const view = new View(n); for (let i = 0; i < n; i++) view[i] = View === BigInt64Array ? BigInt(i) : i; return view; });
  churn(2000);
  let total = 0;
  for (let i = 0; i < n; i += 1 + (i >> 3)) {
    total += typeof mixed[i] === 'string' ? mixed[i].length : mixed[i].i;
    total += doubles[i] * 4 + small[n - 1 - i];
    for (const view of views) total += Number(view[i]);
  }
  mixed[n - 1] = 'last'; doubles[n - 1] = -0; small.length = n >> 1; small[n + 3] = 9;
  return [total, mixed[n - 1], Object.is(doubles[n - 1], -0), small[n - 1], small[n + 3], small.length].join();
}
for (const n of [3, 40, 20000]) out.push(kinds(n));

// Fields far from the start of an object, added and removed.
const wide = {};
for (let i = 0; i < 300; i++) wide['p' + i] = i % 3 ? i : { i };
churn(5000);
for (let i = 0; i < 300; i += 7) delete wide['p' + i];
let fields = 0;
for (const name in wide) fields += typeof wide[name] === 'object' ? wide[name].i * 2 : wide[name];
out.push(fields, Object.keys(wide).length, garbage);
console.log(out.join('\n'));
