// Named stores in the loops of a large unit function at sites marked by a
// dictionary store take a dictionary's existing writable data property at
// the cell's entry hint inline (src/lookups.rs, `inline_store_at`). Other
// keys at the hint, setters, read-only and frozen properties, adds,
// compact receivers and primitives must take the call.
"use strict";
function eq(a, b, m) { if (!Object.is(a, b)) throw new Error(m + ': ' + a + ' !== ' + b); }

function big(list, value, filler) {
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
    try { list[i].x = value + i; } catch (e) { s += e instanceof TypeError ? 1 : 1000; }
  }
  return s;
}

function dictionary(extra) {
  const o = { x: 0 };
  for (let k = 0; k < 40; k++) o['k' + k + extra] = k;
  delete o['k0' + extra];
  return o;
}
const d1 = dictionary('a'), d2 = dictionary('b');
for (let r = 0; r < 20; r++) {
  eq(big([d1, d2, d1], r), 0, 'dictionaries ' + r);
  eq(d1.x, r + 2, 'stored d1 ' + r); eq(d2.x, r + 1, 'stored d2 ' + r);
}
eq(big(null, 0, { a: 1, b: 2, c: 3, d: 4, e: 5 }), 1, 'filler runs');

// The key at another entry index.
const late = {}; for (let k = 0; k < 40; k++) late['k' + k] = k; delete late.k3; late.x = 0;
eq(big([late], 7), 0, 'other entry'); eq(late.x, 7, 'stored at other entry');

// Setter, read-only, frozen, a missing key (add), inherited setter.
let set = null;
Object.defineProperty(d2, 'x', { set(v) { set = v; }, configurable: true });
eq(big([d2], 9), 0, 'setter'); eq(set, 9, 'setter called');
Object.defineProperty(d2, 'x', { value: 5, writable: false, configurable: true });
eq(big([d2], 9), 1, 'read-only throws'); eq(d2.x, 5, 'read-only kept');
const frozen = dictionary('c'); frozen.x = 3; Object.freeze(frozen);
eq(big([frozen], 9), 1, 'frozen throws'); eq(frozen.x, 3, 'frozen kept');
const missing = dictionary('d'); delete missing.x;
eq(big([missing], 4), 0, 'add'); eq(missing.x, 4, 'added');
const sealed = dictionary('e'); delete sealed.x; Object.preventExtensions(sealed);
eq(big([sealed], 4), 1, 'add to non-extensible throws'); eq('x' in sealed, false, 'not added');
let inherited = null;
const child = Object.create(Object.defineProperty(dictionary('f'), 'x', { set(v) { inherited = v; } }));
eq(big([child], 6), 0, 'inherited setter'); eq(inherited, 6, 'inherited setter called');
eq(Object.hasOwn(child, 'x'), false, 'no own property');

// Compact receivers and primitives at the marked site.
const compact = { x: 0 };
eq(big([compact, 'str', 5], 1), 2, 'compact stored, primitives throw'); eq(compact.x, 1, 'compact stored');
eq(big([d1, null], 0), 1, 'null receiver throws');
print('dictionary store inline loops ok');
