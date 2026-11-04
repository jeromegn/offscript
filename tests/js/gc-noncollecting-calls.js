// Keep GC references live across truthiness, argument reads and small numeric
// helpers, then allocate enough garbage to move those references repeatedly.
function check(ok) { if (!ok) throw new Error('noncollecting roots'); }
function exercise(seed, truthy, falsy) {
  const left = { seed, list: [seed, 'keep' + seed] };
  const right = { left, value: seed + 1 };
  for (let i = 0; i < 150; i++) {
    check(!!truthy && !falsy);
    const n = (i * 31 + seed) | 0;
    check(n >= 0 && right.left === left);
    let garbage = [];
    for (let j = 0; j < 100; j++) garbage.push({ a: j, b: 'discard' + n + j });
    check(left.list[0] === seed && left.list[1] === 'keep' + seed);
    check(right.value === seed + 1);
  }
  return right;
}
const cases = [[true, false], [3.5, 0], ['yes', ''], [1n, 0n], [{}, null], [[], undefined]];
for (let i = 0; i < cases.length; i++) {
  const kept = exercise(i, cases[i][0], cases[i][1]);
  check(kept.left.seed === i);
}
// Accessor/proxy slow paths can re-enter JS and allocate; they remain full
// safepoints even when most property reads at a site hit a plain object.
let backing = { p: 7 };
const getter = { get p() { exercise(9, true, false); return 8; } };
const proxy = new Proxy(backing, { get(t, k) { exercise(10, true, false); return t[k]; } });
function read(o, live) { const value = o.p; check(live.marker === 42); return value; }
const live = { marker: 42 };
check(read(backing, live) === 7 && read(getter, live) === 8 && read(proxy, live) === 7);
print('noncollecting roots ok');
