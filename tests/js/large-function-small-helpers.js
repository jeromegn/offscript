// A function large enough to pass Wasmtime's inlining sum threshold still
// inlines the engine's small helpers (typeof and nullish tests, loose
// equality with literals, Array.isArray, number boxing and named reads), and
// internal helpers without an entry epoch check keep their results
// (docs/wasmtime-inlining-epochs.md).
function classify(v, o) {
  let s = 0, t = '';
  if (typeof v === 'string') { s += v.length + 1; t += 's'; }
  if (typeof v === 'number') { s += v * 1; t += 'n'; }
  if (v == null) { s += 1; t += 'u'; }
  if (v == 1) { s += 1; t += 'e'; }
  if (Array.isArray(v)) { s += v.length * 1; t += 'a'; }
  if (typeof v === 'object' && v !== null && !Array.isArray(v)) { s += (v.k | 0) + 1; t += 'o'; }
  if (typeof v === 'function') { s += v() + 1; t += 'f'; }
  if (typeof v === 'undefined') { s -= 1; }
  if (o.a == '1') { s += 3; t += 'q'; }
  s += o.b + 1 * 0.5;
  if (typeof o.c === 'boolean' && o.c) { s += 1; }
  if (v === undefined || v === null) { t += '_'; } else { s += 1 % 7; }
  if (typeof v === 'string') { s += v.length + 2; t += 's'; }
  if (typeof v === 'number') { s += v * 2; t += 'n'; }
  if (v == null) { s += 2; t += 'u'; }
  if (v == 2) { s += 1; t += 'e'; }
  if (Array.isArray(v)) { s += v.length * 2; t += 'a'; }
  if (typeof v === 'object' && v !== null && !Array.isArray(v)) { s += (v.k | 0) + 2; t += 'o'; }
  if (typeof v === 'function') { s += v() + 2; t += 'f'; }
  if (typeof v === 'undefined') { s -= 2; }
  if (o.a == '2') { s += 3; t += 'q'; }
  s += o.b + 2 * 0.5;
  if (typeof o.c === 'boolean' && o.c) { s += 2; }
  if (v === undefined || v === null) { t += '_'; } else { s += 2 % 7; }
  if (typeof v === 'string') { s += v.length + 3; t += 's'; }
  if (typeof v === 'number') { s += v * 3; t += 'n'; }
  if (v == null) { s += 3; t += 'u'; }
  if (v == 3) { s += 1; t += 'e'; }
  if (Array.isArray(v)) { s += v.length * 3; t += 'a'; }
  if (typeof v === 'object' && v !== null && !Array.isArray(v)) { s += (v.k | 0) + 3; t += 'o'; }
  if (typeof v === 'function') { s += v() + 3; t += 'f'; }
  if (typeof v === 'undefined') { s -= 3; }
  if (o.a == '3') { s += 3; t += 'q'; }
  s += o.b + 3 * 0.5;
  if (typeof o.c === 'boolean' && o.c) { s += 3; }
  if (v === undefined || v === null) { t += '_'; } else { s += 3 % 7; }
  if (typeof v === 'string') { s += v.length + 4; t += 's'; }
  if (typeof v === 'number') { s += v * 4; t += 'n'; }
  if (v == null) { s += 4; t += 'u'; }
  if (v == 4) { s += 1; t += 'e'; }
  if (Array.isArray(v)) { s += v.length * 4; t += 'a'; }
  if (typeof v === 'object' && v !== null && !Array.isArray(v)) { s += (v.k | 0) + 4; t += 'o'; }
  if (typeof v === 'function') { s += v() + 4; t += 'f'; }
  if (typeof v === 'undefined') { s -= 4; }
  if (o.a == '4') { s += 3; t += 'q'; }
  s += o.b + 4 * 0.5;
  if (typeof o.c === 'boolean' && o.c) { s += 4; }
  if (v === undefined || v === null) { t += '_'; } else { s += 4 % 7; }
  if (typeof v === 'string') { s += v.length + 5; t += 's'; }
  if (typeof v === 'number') { s += v * 5; t += 'n'; }
  if (v == null) { s += 5; t += 'u'; }
  if (v == 5) { s += 1; t += 'e'; }
  if (Array.isArray(v)) { s += v.length * 5; t += 'a'; }
  if (typeof v === 'object' && v !== null && !Array.isArray(v)) { s += (v.k | 0) + 5; t += 'o'; }
  if (typeof v === 'function') { s += v() + 5; t += 'f'; }
  if (typeof v === 'undefined') { s -= 5; }
  if (o.a == '5') { s += 3; t += 'q'; }
  s += o.b + 5 * 0.5;
  if (typeof o.c === 'boolean' && o.c) { s += 5; }
  if (v === undefined || v === null) { t += '_'; } else { s += 5 % 7; }
  if (typeof v === 'string') { s += v.length + 6; t += 's'; }
  if (typeof v === 'number') { s += v * 6; t += 'n'; }
  if (v == null) { s += 6; t += 'u'; }
  if (v == 6) { s += 1; t += 'e'; }
  if (Array.isArray(v)) { s += v.length * 6; t += 'a'; }
  if (typeof v === 'object' && v !== null && !Array.isArray(v)) { s += (v.k | 0) + 6; t += 'o'; }
  if (typeof v === 'function') { s += v() + 6; t += 'f'; }
  if (typeof v === 'undefined') { s -= 6; }
  if (o.a == '6') { s += 3; t += 'q'; }
  s += o.b + 6 * 0.5;
  if (typeof o.c === 'boolean' && o.c) { s += 6; }
  if (v === undefined || v === null) { t += '_'; } else { s += 6 % 7; }
  if (typeof v === 'string') { s += v.length + 7; t += 's'; }
  if (typeof v === 'number') { s += v * 7; t += 'n'; }
  if (v == null) { s += 7; t += 'u'; }
  if (v == 7) { s += 1; t += 'e'; }
  if (Array.isArray(v)) { s += v.length * 7; t += 'a'; }
  if (typeof v === 'object' && v !== null && !Array.isArray(v)) { s += (v.k | 0) + 7; t += 'o'; }
  if (typeof v === 'function') { s += v() + 7; t += 'f'; }
  if (typeof v === 'undefined') { s -= 7; }
  if (o.a == '7') { s += 3; t += 'q'; }
  s += o.b + 7 * 0.5;
  if (typeof o.c === 'boolean' && o.c) { s += 7; }
  if (v === undefined || v === null) { t += '_'; } else { s += 7 % 7; }
  if (typeof v === 'string') { s += v.length + 8; t += 's'; }
  if (typeof v === 'number') { s += v * 8; t += 'n'; }
  if (v == null) { s += 8; t += 'u'; }
  if (v == 8) { s += 1; t += 'e'; }
  if (Array.isArray(v)) { s += v.length * 8; t += 'a'; }
  if (typeof v === 'object' && v !== null && !Array.isArray(v)) { s += (v.k | 0) + 8; t += 'o'; }
  if (typeof v === 'function') { s += v() + 8; t += 'f'; }
  if (typeof v === 'undefined') { s -= 8; }
  if (o.a == '8') { s += 3; t += 'q'; }
  s += o.b + 8 * 0.5;
  if (typeof o.c === 'boolean' && o.c) { s += 8; }
  if (v === undefined || v === null) { t += '_'; } else { s += 8 % 7; }
  if (typeof v === 'string') { s += v.length + 9; t += 's'; }
  if (typeof v === 'number') { s += v * 9; t += 'n'; }
  if (v == null) { s += 9; t += 'u'; }
  if (v == 9) { s += 1; t += 'e'; }
  if (Array.isArray(v)) { s += v.length * 9; t += 'a'; }
  if (typeof v === 'object' && v !== null && !Array.isArray(v)) { s += (v.k | 0) + 9; t += 'o'; }
  if (typeof v === 'function') { s += v() + 9; t += 'f'; }
  if (typeof v === 'undefined') { s -= 9; }
  if (o.a == '9') { s += 3; t += 'q'; }
  s += o.b + 9 * 0.5;
  if (typeof o.c === 'boolean' && o.c) { s += 9; }
  if (v === undefined || v === null) { t += '_'; } else { s += 9 % 7; }
  if (typeof v === 'string') { s += v.length + 10; t += 's'; }
  if (typeof v === 'number') { s += v * 10; t += 'n'; }
  if (v == null) { s += 10; t += 'u'; }
  if (v == 10) { s += 1; t += 'e'; }
  if (Array.isArray(v)) { s += v.length * 10; t += 'a'; }
  if (typeof v === 'object' && v !== null && !Array.isArray(v)) { s += (v.k | 0) + 10; t += 'o'; }
  if (typeof v === 'function') { s += v() + 10; t += 'f'; }
  if (typeof v === 'undefined') { s -= 10; }
  if (o.a == '10') { s += 3; t += 'q'; }
  s += o.b + 10 * 0.5;
  if (typeof o.c === 'boolean' && o.c) { s += 10; }
  if (v === undefined || v === null) { t += '_'; } else { s += 10 % 7; }
  if (typeof v === 'string') { s += v.length + 11; t += 's'; }
  if (typeof v === 'number') { s += v * 11; t += 'n'; }
  if (v == null) { s += 11; t += 'u'; }
  if (v == 11) { s += 1; t += 'e'; }
  if (Array.isArray(v)) { s += v.length * 11; t += 'a'; }
  if (typeof v === 'object' && v !== null && !Array.isArray(v)) { s += (v.k | 0) + 11; t += 'o'; }
  if (typeof v === 'function') { s += v() + 11; t += 'f'; }
  if (typeof v === 'undefined') { s -= 11; }
  if (o.a == '11') { s += 3; t += 'q'; }
  s += o.b + 11 * 0.5;
  if (typeof o.c === 'boolean' && o.c) { s += 11; }
  if (v === undefined || v === null) { t += '_'; } else { s += 11 % 7; }
  if (typeof v === 'string') { s += v.length + 12; t += 's'; }
  if (typeof v === 'number') { s += v * 12; t += 'n'; }
  if (v == null) { s += 12; t += 'u'; }
  if (v == 12) { s += 1; t += 'e'; }
  if (Array.isArray(v)) { s += v.length * 12; t += 'a'; }
  if (typeof v === 'object' && v !== null && !Array.isArray(v)) { s += (v.k | 0) + 12; t += 'o'; }
  if (typeof v === 'function') { s += v() + 12; t += 'f'; }
  if (typeof v === 'undefined') { s -= 12; }
  if (o.a == '12') { s += 3; t += 'q'; }
  s += o.b + 12 * 0.5;
  if (typeof o.c === 'boolean' && o.c) { s += 12; }
  if (v === undefined || v === null) { t += '_'; } else { s += 12 % 7; }
  if (typeof v === 'string') { s += v.length + 13; t += 's'; }
  if (typeof v === 'number') { s += v * 13; t += 'n'; }
  if (v == null) { s += 13; t += 'u'; }
  if (v == 13) { s += 1; t += 'e'; }
  if (Array.isArray(v)) { s += v.length * 13; t += 'a'; }
  if (typeof v === 'object' && v !== null && !Array.isArray(v)) { s += (v.k | 0) + 13; t += 'o'; }
  if (typeof v === 'function') { s += v() + 13; t += 'f'; }
  if (typeof v === 'undefined') { s -= 13; }
  if (o.a == '13') { s += 3; t += 'q'; }
  s += o.b + 13 * 0.5;
  if (typeof o.c === 'boolean' && o.c) { s += 13; }
  if (v === undefined || v === null) { t += '_'; } else { s += 13 % 7; }
  if (typeof v === 'string') { s += v.length + 14; t += 's'; }
  if (typeof v === 'number') { s += v * 14; t += 'n'; }
  if (v == null) { s += 14; t += 'u'; }
  if (v == 14) { s += 1; t += 'e'; }
  if (Array.isArray(v)) { s += v.length * 14; t += 'a'; }
  if (typeof v === 'object' && v !== null && !Array.isArray(v)) { s += (v.k | 0) + 14; t += 'o'; }
  if (typeof v === 'function') { s += v() + 14; t += 'f'; }
  if (typeof v === 'undefined') { s -= 14; }
  if (o.a == '14') { s += 3; t += 'q'; }
  s += o.b + 14 * 0.5;
  if (typeof o.c === 'boolean' && o.c) { s += 14; }
  if (v === undefined || v === null) { t += '_'; } else { s += 14 % 7; }
  if (typeof v === 'string') { s += v.length + 15; t += 's'; }
  if (typeof v === 'number') { s += v * 15; t += 'n'; }
  if (v == null) { s += 15; t += 'u'; }
  if (v == 15) { s += 1; t += 'e'; }
  if (Array.isArray(v)) { s += v.length * 15; t += 'a'; }
  if (typeof v === 'object' && v !== null && !Array.isArray(v)) { s += (v.k | 0) + 15; t += 'o'; }
  if (typeof v === 'function') { s += v() + 15; t += 'f'; }
  if (typeof v === 'undefined') { s -= 15; }
  if (o.a == '15') { s += 3; t += 'q'; }
  s += o.b + 15 * 0.5;
  if (typeof o.c === 'boolean' && o.c) { s += 15; }
  if (v === undefined || v === null) { t += '_'; } else { s += 15 % 7; }
  if (typeof v === 'string') { s += v.length + 16; t += 's'; }
  if (typeof v === 'number') { s += v * 16; t += 'n'; }
  if (v == null) { s += 16; t += 'u'; }
  if (v == 16) { s += 1; t += 'e'; }
  if (Array.isArray(v)) { s += v.length * 16; t += 'a'; }
  if (typeof v === 'object' && v !== null && !Array.isArray(v)) { s += (v.k | 0) + 16; t += 'o'; }
  if (typeof v === 'function') { s += v() + 16; t += 'f'; }
  if (typeof v === 'undefined') { s -= 16; }
  if (o.a == '16') { s += 3; t += 'q'; }
  s += o.b + 16 * 0.5;
  if (typeof o.c === 'boolean' && o.c) { s += 16; }
  if (v === undefined || v === null) { t += '_'; } else { s += 16 % 7; }
  if (typeof v === 'string') { s += v.length + 17; t += 's'; }
  if (typeof v === 'number') { s += v * 17; t += 'n'; }
  if (v == null) { s += 17; t += 'u'; }
  if (v == 17) { s += 1; t += 'e'; }
  if (Array.isArray(v)) { s += v.length * 17; t += 'a'; }
  if (typeof v === 'object' && v !== null && !Array.isArray(v)) { s += (v.k | 0) + 17; t += 'o'; }
  if (typeof v === 'function') { s += v() + 17; t += 'f'; }
  if (typeof v === 'undefined') { s -= 17; }
  if (o.a == '17') { s += 3; t += 'q'; }
  s += o.b + 17 * 0.5;
  if (typeof o.c === 'boolean' && o.c) { s += 17; }
  if (v === undefined || v === null) { t += '_'; } else { s += 17 % 7; }
  if (typeof v === 'string') { s += v.length + 18; t += 's'; }
  if (typeof v === 'number') { s += v * 18; t += 'n'; }
  if (v == null) { s += 18; t += 'u'; }
  if (v == 18) { s += 1; t += 'e'; }
  if (Array.isArray(v)) { s += v.length * 18; t += 'a'; }
  if (typeof v === 'object' && v !== null && !Array.isArray(v)) { s += (v.k | 0) + 18; t += 'o'; }
  if (typeof v === 'function') { s += v() + 18; t += 'f'; }
  if (typeof v === 'undefined') { s -= 18; }
  if (o.a == '18') { s += 3; t += 'q'; }
  s += o.b + 18 * 0.5;
  if (typeof o.c === 'boolean' && o.c) { s += 18; }
  if (v === undefined || v === null) { t += '_'; } else { s += 18 % 7; }
  if (typeof v === 'string') { s += v.length + 19; t += 's'; }
  if (typeof v === 'number') { s += v * 19; t += 'n'; }
  if (v == null) { s += 19; t += 'u'; }
  if (v == 19) { s += 1; t += 'e'; }
  if (Array.isArray(v)) { s += v.length * 19; t += 'a'; }
  if (typeof v === 'object' && v !== null && !Array.isArray(v)) { s += (v.k | 0) + 19; t += 'o'; }
  if (typeof v === 'function') { s += v() + 19; t += 'f'; }
  if (typeof v === 'undefined') { s -= 19; }
  if (o.a == '19') { s += 3; t += 'q'; }
  s += o.b + 19 * 0.5;
  if (typeof o.c === 'boolean' && o.c) { s += 19; }
  if (v === undefined || v === null) { t += '_'; } else { s += 19 % 7; }
  if (typeof v === 'string') { s += v.length + 20; t += 's'; }
  if (typeof v === 'number') { s += v * 20; t += 'n'; }
  if (v == null) { s += 20; t += 'u'; }
  if (v == 20) { s += 1; t += 'e'; }
  if (Array.isArray(v)) { s += v.length * 20; t += 'a'; }
  if (typeof v === 'object' && v !== null && !Array.isArray(v)) { s += (v.k | 0) + 20; t += 'o'; }
  if (typeof v === 'function') { s += v() + 20; t += 'f'; }
  if (typeof v === 'undefined') { s -= 20; }
  if (o.a == '20') { s += 3; t += 'q'; }
  s += o.b + 20 * 0.5;
  if (typeof o.c === 'boolean' && o.c) { s += 20; }
  if (v === undefined || v === null) { t += '_'; } else { s += 20 % 7; }
  if (typeof v === 'string') { s += v.length + 21; t += 's'; }
  if (typeof v === 'number') { s += v * 21; t += 'n'; }
  if (v == null) { s += 21; t += 'u'; }
  if (v == 21) { s += 1; t += 'e'; }
  if (Array.isArray(v)) { s += v.length * 21; t += 'a'; }
  if (typeof v === 'object' && v !== null && !Array.isArray(v)) { s += (v.k | 0) + 21; t += 'o'; }
  if (typeof v === 'function') { s += v() + 21; t += 'f'; }
  if (typeof v === 'undefined') { s -= 21; }
  if (o.a == '21') { s += 3; t += 'q'; }
  s += o.b + 21 * 0.5;
  if (typeof o.c === 'boolean' && o.c) { s += 21; }
  if (v === undefined || v === null) { t += '_'; } else { s += 21 % 7; }
  if (typeof v === 'string') { s += v.length + 22; t += 's'; }
  if (typeof v === 'number') { s += v * 22; t += 'n'; }
  if (v == null) { s += 22; t += 'u'; }
  if (v == 22) { s += 1; t += 'e'; }
  if (Array.isArray(v)) { s += v.length * 22; t += 'a'; }
  if (typeof v === 'object' && v !== null && !Array.isArray(v)) { s += (v.k | 0) + 22; t += 'o'; }
  if (typeof v === 'function') { s += v() + 22; t += 'f'; }
  if (typeof v === 'undefined') { s -= 22; }
  if (o.a == '22') { s += 3; t += 'q'; }
  s += o.b + 22 * 0.5;
  if (typeof o.c === 'boolean' && o.c) { s += 22; }
  if (v === undefined || v === null) { t += '_'; } else { s += 22 % 7; }
  if (typeof v === 'string') { s += v.length + 23; t += 's'; }
  if (typeof v === 'number') { s += v * 23; t += 'n'; }
  if (v == null) { s += 23; t += 'u'; }
  if (v == 23) { s += 1; t += 'e'; }
  if (Array.isArray(v)) { s += v.length * 23; t += 'a'; }
  if (typeof v === 'object' && v !== null && !Array.isArray(v)) { s += (v.k | 0) + 23; t += 'o'; }
  if (typeof v === 'function') { s += v() + 23; t += 'f'; }
  if (typeof v === 'undefined') { s -= 23; }
  if (o.a == '23') { s += 3; t += 'q'; }
  s += o.b + 23 * 0.5;
  if (typeof o.c === 'boolean' && o.c) { s += 23; }
  if (v === undefined || v === null) { t += '_'; } else { s += 23 % 7; }
  if (typeof v === 'string') { s += v.length + 24; t += 's'; }
  if (typeof v === 'number') { s += v * 24; t += 'n'; }
  if (v == null) { s += 24; t += 'u'; }
  if (v == 24) { s += 1; t += 'e'; }
  if (Array.isArray(v)) { s += v.length * 24; t += 'a'; }
  if (typeof v === 'object' && v !== null && !Array.isArray(v)) { s += (v.k | 0) + 24; t += 'o'; }
  if (typeof v === 'function') { s += v() + 24; t += 'f'; }
  if (typeof v === 'undefined') { s -= 24; }
  if (o.a == '24') { s += 3; t += 'q'; }
  s += o.b + 24 * 0.5;
  if (typeof o.c === 'boolean' && o.c) { s += 24; }
  if (v === undefined || v === null) { t += '_'; } else { s += 24 % 7; }
  return s.toFixed(1) + ':' + t.length + ':' + t.slice(0, 12);
}

const values = ['abc', 7, null, undefined, [1, 2, 3], { k: 4 }, () => 2, 12, '', 0, true];
const objects = [{ a: '3', b: 1, c: true }, { a: 3, b: 2.5, c: false }, { a: null, b: -1 }];
const out = [];
for (let r = 0; r < 3; r++) {
  for (const v of values) {
    for (const o of objects) out.push(classify(v, o));
  }
}
for (let i = 0; i < values.length * objects.length; i++) {
  if (out[i] !== out[i + values.length * objects.length]) throw new Error('unstable ' + i);
}
for (let i = 0; i < values.length; i++) console.log(out.slice(i * objects.length, (i + 1) * objects.length).join(' '));

// A call tree of small internal functions without loops: 4^6 leaf calls.
function leaf(x) { return { v: x + 1 }; }
function tree1(x) { return { v: leaf(x).v + leaf(x + 1).v + leaf(x + 2).v + leaf(x + 3).v }; }
function tree2(x) { return { v: tree1(x).v + tree1(x + 1).v + tree1(x + 2).v + tree1(x + 3).v }; }
function tree3(x) { return { v: tree2(x).v + tree2(x + 1).v + tree2(x + 2).v + tree2(x + 3).v }; }
function tree4(x) { return { v: tree3(x).v + tree3(x + 1).v + tree3(x + 2).v + tree3(x + 3).v }; }
function tree5(x) { return { v: tree4(x).v + tree4(x + 1).v + tree4(x + 2).v + tree4(x + 3).v }; }
function tree6(x) { return { v: tree5(x).v + tree5(x + 1).v + tree5(x + 2).v + tree5(x + 3).v }; }
console.log(tree6(1).v);
