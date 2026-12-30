// Functions keep their context in one register throughout. Calls across
// functions and units, exceptions thrown through many of them, and code that
// goes on in a handler must not mix contexts or saved registers up.
'use strict';
const out = [];
let counter = 0;
const bump = (by) => (counter += by);
const table = [
  (a, b) => a + b, (a, b) => a - b, (a, b) => { throw new RangeError(a + ':' + b); },
  function (a, b) { return this === undefined ? a * b : -1; },
  (a, b) => { throw a; },
];

function mix(n, a, b, c, d, e) {
  let caught = 0;
  let text = '';
  const start = counter;
  for (let i = 0; i < n; i++) {
    const f = table[((i * 7 + a) >>> 0) % table.length];
    try {
      a = (f(a, i) + b) | 0;
      bump(1);
      b = Math.max(a & 1023, c);
      if (i % 5 === 0) throw new TypeError('t' + i);
    } catch (error) {
      caught++;
      bump(2);
      if (error instanceof RangeError) text += error.message.length;
      else if (error instanceof TypeError) text += error.message[0];
      else text += typeof error;
      a = (a ^ b) + c;
    } finally {
      bump(4);
      c = (c + d + e) % 997;
    }
  }
  return [a, b, c, d, e, caught, counter - start, text].join('/');
}
for (let round = 0; round < 3; round++) out.push(mix(40, round, 2, 3, 5, 7));

// Handlers at different depths, each with values that live across the calls.
function deep(level, seen) {
  const mine = { level, tag: 'L' + level };
  try {
    if (level === 0) throw Object.assign(new Error('bottom'), { path: [] });
    return deep(level - 1, seen + mine.tag.length) + 1;
  } catch (error) {
    error.path.push(mine.tag + ':' + seen);
    if (level % 7 === 6) return error.path.length * 100;
    throw error;
  }
}
out.push(deep(30, 0));
try { deep(5, 0); out.push('missing'); } catch (error) { out.push(error.message + ' ' + error.path.join()); }

// Suspension leaves and re-enters functions with other registers.
async function worker(id, n) {
  let total = 0;
  for (let i = 0; i < n; i++) {
    try {
      total += await (i % 3 === 2 ? Promise.reject(i) : bump(0) * 0 + i);
    } catch (reason) {
      total += reason * 100;
    }
    total += id;
  }
  return total;
}
function* walk(node) {
  if (!node) return 0;
  try {
    const left = yield* walk(node.left);
    yield node.value;
    return left + 1 + (yield* walk(node.right));
  } finally {
    bump(1);
  }
}
const build = (lo, hi) => lo > hi ? null
  : { value: (lo + hi) >> 1, left: build(lo, ((lo + hi) >> 1) - 1), right: build(((lo + hi) >> 1) + 1, hi) };
const before = counter;
out.push([...walk(build(1, 31))].join(), counter - before);
Promise.all([1, 2, 3].map((id) => worker(id, 7 + id))).then((totals) => {
  out.push(totals.join());
  console.log(out.join('\n'));
});
