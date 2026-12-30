// Loops check for interruption where they repeat, not where they start. Every
// way to leave, repeat and nest them must still behave the same, also without
// a single repetition and around bulk copies of either size.
'use strict';
const out = [];
function log(name, value) { out.push(name + '=' + value); }

function shapes(n) {
  let s = '';
  for (let i = 0; i < n; i++) { if (i === 2) continue; if (i === 5) break; s += i; }
  s += '|';
  let i = 0;
  do { s += i; } while (++i < n && i < 3);
  s += '|';
  while (i > n) i--;
  outer: for (let a = 0; a < 3; a++) {
    for (let b = 0; ; b++) {
      if (b > a) continue outer;
      if (a === 2 && b === 1) break outer;
      s += a * 10 + b + ',';
    }
  }
  s += '|';
  for (;;) { if (i-- <= -2) break; }
  return s + i;
}
for (const n of [0, 1, 3, 9]) log('shapes' + n, shapes(n));

function finallyLoops(n) {
  let s = '';
  for (let i = 0; i < n; i++) {
    try {
      if (i % 4 === 1) continue;
      if (i % 4 === 2) throw i;
      if (i === 7) break;
      s += 'a';
    } catch (e) {
      s += 'c' + e;
      if (e === 6) continue;
    } finally {
      s += 'f';
    }
    s += '.';
  }
  return s;
}
log('finally', finallyLoops(20));

function* pairs(n) { for (let i = 0; i < n; i++) for (let j = 0; j < i; j++) yield i * j; }
let sum = 0;
for (const x of pairs(20)) { if (x > 200) break; sum += x; }
log('generator', sum);

// Bulk operations below and above the size that is checked.
for (const size of [0, 1, 15, 1023, 1024, 1025, 5000]) {
  const bytes = new Uint8Array(size).fill(7);
  const copy = bytes.slice();
  copy.copyWithin(1, 0);
  const array = new Array(size).fill(1).map((x, i) => x + i);
  const joined = array.concat(array.slice(0, 10));
  joined.splice(1, 2);
  const text = 'xy'.repeat(size);
  log('bulk' + size, [copy.reduce((a, b) => a + b, 0), joined.length, joined.reduce((a, b) => a + b, 0),
    text.length, text.slice(-1), text.replace(/y/g, '').length].join());
}

// The loop variable's copy per iteration, and a closure in the condition.
const functions = [];
for (let i = 0, step = () => i++; i < 4; step(), i++) functions.push(() => i);
log('closures', functions.length < 5 ? functions.slice(0, 3).map(f => f()).join() : 'many');

let long = 0;
for (let i = 0; i < 300000; i++) long = (long + i * 3) % 1000003;
log('long', long);
console.log(out.join('\n'));
