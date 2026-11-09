// Named reads in the loops of large unit functions at sites that never
// recorded an own shape take a dictionary's own data property at the cell's
// entry hint inline (src/lookups.rs, `inline_split_at`), plain and split
// reads alike. Other keys at the hint, deleted, accessor and inherited
// properties, compact receivers and primitives must take the call.
function eq(a, b, m) { if (!Object.is(a, b)) throw new Error(m + ': ' + a + ' !== ' + b); }

function big(list, filler) {
  let s = 0;
  if (filler) {
    let a = filler.a, b = filler.b, c = filler.c, d = filler.d, e = filler.e;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 2; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 3; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 4; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 5; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 6; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 7; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 8; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 9; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 10; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 11; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 12; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 13; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 14; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 15; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 16; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 17; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 18; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 19; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 20; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 21; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 22; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 23; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 24; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 25; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    filler.out = a + b + c + d + e;
    return 1;
  }
  for (let i = 0; i < list.length; i++) {
    const item = list[i];
    const v = item.x - 0.5;
    s += v * 2;
  }
  return s;
}

function bigPlain(list, filler) {
  let s = 0;
  if (filler) {
    let a = filler.a, b = filler.b, c = filler.c, d = filler.d, e = filler.e;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 2; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 3; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 4; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 5; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 6; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 7; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 8; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 9; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 10; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 11; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 12; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 13; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 14; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 15; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 16; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 17; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 18; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 19; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 20; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 21; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 22; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 23; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 24; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    a = a * 1.5 + b - c / 3 + filler.a; b = b - a * 0.25 + d * 25; c = c + e - a * b / 7; d = d * 0.5 + c - filler.d; e = e + a - b + c - d;
    filler.out = a + b + c + d + e;
    return 1;
  }
  for (let i = 0; i < list.length; i++) {
    const v = list[i].x;
    s += typeof v === 'number' ? v : (v === undefined ? 1000 : 100);
  }
  return s;
}

function dictionary(x, extra) {
  const o = { x: x };
  for (let k = 0; k < 40; k++) o['k' + k + extra] = k;
  delete o['k0' + extra];
  return o;
}
const d1 = dictionary(1, 'a'), d2 = dictionary(2, 'b');
const late = {}; for (let k = 0; k < 40; k++) late['k' + k] = k; delete late.k3; late.x = 4;
for (let r = 0; r < 20; r++) {
  eq(big([d1, d2, d1]), 2 * (1 + 2 + 1 - 1.5), 'split dictionaries ' + r);
  eq(bigPlain([d1, d2, d1]), 4, 'plain dictionaries ' + r);
}
eq(big(null, { a: 1, b: 2, c: 3, d: 4, e: 5 }), 1, 'filler runs');
eq(bigPlain(null, { a: 1, b: 2, c: 3, d: 4, e: 5 }), 1, 'filler runs (plain)');

// Same sites: a key elsewhere in the entries, writes, non-Numbers.
eq(big([late]), 7, 'other entry index');
eq(bigPlain([late]), 4, 'other entry index (plain)');
d1.x = 10; eq(big([d1]), 19, 'write seen');
d1.x = '3'; eq(big([d1]), 5, 'string value'); eq(bigPlain([d1]), 100, 'string value (plain)');
d1.x = undefined; eq(big([d1]), NaN, 'undefined value'); eq(bigPlain([d1]), 1000, 'undefined (plain)');
d1.x = 1;

// The entry becomes an accessor, read-only, deleted, or inherited.
let gets = 0;
Object.defineProperty(d2, 'x', { get() { gets++; return 6; }, configurable: true });
eq(big([d2]), 11, 'accessor'); eq(bigPlain([d2]), 6, 'accessor (plain)'); eq(gets, 2, 'getter per read');
Object.defineProperty(d2, 'x', { value: 8, writable: false, configurable: true });
eq(big([d2]), 15, 'read-only data'); eq(bigPlain([d2]), 8, 'read-only data (plain)');
delete d2.x; eq(big([d2]), NaN, 'deleted'); eq(bigPlain([d2]), 1000, 'deleted (plain)');
const child = Object.create(d1); eq(big([child]), 1, 'inherited'); eq(bigPlain([child]), 1, 'inherited (plain)');

// Compact receivers and primitives at a dictionary site.
eq(big([{ x: 2 }, 'str', 5]), 3 + NaN, 'compact and primitives');
eq(bigPlain([{ x: 2 }, 'str', 5]), 2 + 1000 + 1000, 'compact and primitives (plain)');
if (typeof Proxy === 'function') {
  const p = new Proxy(d1, { get(t, key) { return key === 'x' ? 21 : undefined; } });
  eq(bigPlain([p]), 21, 'proxy');
}
let threw = null;
try { bigPlain([d1, null]); } catch (e) { threw = e; }
eq(threw instanceof TypeError, true, 'null receiver throws');
print('dictionary read inline loops ok');
