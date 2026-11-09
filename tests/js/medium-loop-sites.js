// A function under the large-function size with many split read and store
// sites in loops takes all its loop sites inline (src/lookups.rs,
// `INLINE_LOOP_SITES`), like plb-nbody's `advance`. Store sites marked by a
// dictionary store call the runtime's general store directly. Other shapes,
// dictionaries, accessors, read-only and frozen properties, adds,
// non-Number values and primitives must keep their semantics.
"use strict";
function eq(a, b, m) { if (!Object.is(a, b)) throw new Error(m + ': ' + a + ' !== ' + b); }

function step(list, dt) {
  let moved = 0;
  for (let i = 0; i < list.length; i++) {
    const b = list[i];
    const vx = b.vx, vy = b.vy, vz = b.vz;
    b.x = b.x + dt * vx;
    b.y = b.y + dt * vy;
    b.z = b.z + dt * vz;
    b.vx = vx * 0.5;
    b.vy = vy * 0.5;
    b.vz = vz * 0.5;
    moved += b.x - b.y + b.z;
  }
  return moved;
}

function each(list, dt) {
  let errors = 0;
  for (const b of list) {
    try { step([b], dt); } catch (e) { errors += e instanceof TypeError ? 1 : 1000; }
  }
  return errors;
}

function Body(x) { this.x = x; this.y = 0; this.z = 0; this.vx = 2; this.vy = 4; this.vz = 8; }
const plain = [new Body(1), new Body(2), new Body(3)];
for (let r = 0; r < 30; r++) step(plain, 1);
eq(plain[0].vx, 2 / 2 ** 30, 'velocity halves');
eq(plain[2].x, 3 + 2 * (2 - 2 / 2 ** 30), 'position sums');

// The same sites, other receivers.
const dict = new Body(1); for (let k = 0; k < 64; k++) dict['k' + k] = k; delete dict.k0;
let sets = 0;
const accessor = new Body(1);
Object.defineProperty(accessor, 'x', { get() { return 10; }, set(v) { sets++; }, enumerable: true });
const frozen = Object.freeze(new Body(1));
const readOnly = Object.defineProperty(new Body(1), 'z', { value: 7, writable: false });
const literal = { vz: 8, vy: 4, vx: 2, z: 0, y: 0, x: 1 };
const strings = new Body('1'); strings.vx = '2';
const empty = {};
const child = Object.create(new Body(1));
for (let r = 0; r < 3; r++) {
  const all = [new Body(1), dict, accessor, frozen, readOnly, literal, strings, empty, child, 5];
  const before = sets;
  eq(each(all, 1), 3, 'frozen, read-only and primitive throw ' + r);
  eq(sets, before + 1, 'setter ' + r);
  eq(frozen.x, 1, 'frozen kept ' + r);
  eq(readOnly.z, 7, 'read-only kept ' + r);
}
eq(dict.x, 1 + 2 + 1 + 0.5, 'dictionary moved');
eq(dict.vx, 0.25, 'dictionary velocity');
eq(literal.x, 1 + 2 + 1 + 0.5, 'literal shape moved');
eq(strings.x, '1210.5', 'string concatenates');
eq(Number.isNaN(empty.x), true, 'missing fields give NaN');
eq(Object.hasOwn(child, 'x') && Object.hasOwn(child, 'vx'), true, 'child gets own fields');
eq(Object.getPrototypeOf(child).x, 1, 'prototype kept');
eq(each([null], 1), 1, 'null receiver throws');
eq(each([5], 1), 1, 'primitive store throws in strict code');
print('medium loop sites ok');
