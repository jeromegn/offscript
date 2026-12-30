'use strict';

// Keys publish their weak tables in batches. Lookups must not depend on when
// that happens: between a table's first insertion, its growth and any
// collection, for keys that die at once and keys that live on.

function eq(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': expected ' + String(expected) + ', got ' + String(actual));
}

function churn(bytes) {
  let last;
  for (let i = 0; i < bytes; i += 64) last = { i, next: null, text: 'x' };
  return last;
}

const maps = [];
for (let i = 0; i < 20; i++) maps.push(new WeakMap());
const kept = [];
let checked = 0;

for (let round = 0; round < 30; round++) {
  const request = new WeakMap();
  const seen = new WeakSet();
  const keys = [];
  for (let i = 0; i < 150; i++) {
    const key = i % 5 === 0 ? () => i : i % 7 === 0 ? [i] : { i };
    keys.push(key);
    request.set(key, { round, i, key });
    if (i % 3 === 0) seen.add(key);
    // Growing tables replace their backing while the old one is staged.
    if (i % 25 === 0) for (let m = 0; m < maps.length; m++) maps[m].set(key, m * 1000 + i);
    if (i === 70 && round % 4 === 0) churn(1 << 20);
  }
  for (let i = 0; i < 150; i++) {
    const value = request.get(keys[i]);
    eq(value.round, round, 'round');
    eq(value.i, i, 'value');
    eq(value.key, keys[i], 'a value that refers to its key');
    eq(seen.has(keys[i]), i % 3 === 0, 'set');
    if (i % 25 === 0) {
      for (let m = 0; m < maps.length; m++) eq(maps[m].get(keys[i]), m * 1000 + i, 'grown table');
      if (round % 2) for (let m = 0; m < maps.length - 1; m++) eq(maps[m].delete(keys[i]), true, 'delete');
    }
    checked++;
  }
  kept.push([keys[25], keys[1], request]);
}

churn(16 << 20);

for (let round = 0; round < kept.length; round++) {
  const [grown, plain, request] = kept[round];
  eq(request.get(plain).i, 1, 'kept key');
  eq(request.get(grown).round, round, 'kept key with a grown table');
  for (let m = 0; m < maps.length; m++) {
    const present = round % 2 === 0 || m === maps.length - 1;
    eq(maps[m].has(grown), present, 'kept entry');
    if (present) eq(maps[m].get(grown), m * 1000 + 25, 'kept entry value');
  }
}

// A chain of entries, each reachable only through the one before.
{
  const map = new WeakMap();
  const first = {};
  let key = first;
  for (let i = 0; i < 300; i++) {
    const next = { i };
    map.set(key, next);
    key = next;
  }
  key = null;
  churn(8 << 20);
  let length = 0;
  for (let at = first; map.has(at); at = map.get(at)) length++;
  eq(length, 300, 'chain');
}

console.log('weak tables ok ' + checked);
