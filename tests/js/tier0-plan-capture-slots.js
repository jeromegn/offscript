// Promoted closures whose interpreted parent was prepared as a creation plan
// read their captures from the plan's Scope layout when the parent creates
// every closure outside lexical environments (docs/variable-slots.md), and
// by name otherwise: a closure created in a `for (let …)` loop, a block, a
// catch clause or a class must see its own environment.
var out = [];
function hot(f, n) { var r; for (var i = 0; i < n; i++) r = f(i); return r; }

function flatParent(seed) {
  var total = seed, step = 3;
  let label = 'flat';
  const fixed = 7;
  function add(x) { total += x * step; return total; }
  var read = function () { return label + ':' + total + ':' + fixed; };
  var arrow = (x) => x + fixed + seed;
  return [add, read, arrow, function (v) { label = v; }];
}
var flat = flatParent(1);
hot(flat[0], 200);
flat[3]('renamed');
out.push(hot(flat[1], 50), hot(flat[2], 50));

function loopParent(n) {
  var made = [];
  for (let i = 0; i < n; i++) {
    let doubled = i * 2;
    made.push(function (x) { return i * 1000 + doubled + x; });
  }
  return made;
}
var loops = loopParent(4);
out.push(loops.map(function (f) { return hot(f, 50); }).join(','));

function blockParent(a) {
  var made = [];
  { let inner = a + 1; made.push(function () { return inner; }); }
  try { throw a + 2; } catch (e) { made.push(function () { return e; }); }
  class Box { static get() { return a + 3; } }
  made.push(function () { return Box.get(); });
  if (a) { function hoisted() { return a + 4; } made.push(hoisted); }
  return made;
}
out.push(blockParent(10).map(function (f) { return hot(f, 50); }).join(','));

function sameNames(x) {
  var made = [function () { return x; }];
  for (let x = 100; x < 102; x++) made.push(function () { return x; });
  return made;
}
out.push(sameNames(5).map(function (f) { return hot(f, 50); }).join(','));

function otherHeads(o) {
  var made = [];
  for (const k in o) made.push(function () { return k + o[k]; });
  for (const v of [7, 8]) made.push(() => v);
  switch (o.a) { case 1: let s = 's' + o.a; made.push(function () { return s; }); }
  label: { let l = 'L'; made.push(() => l); break label; }
  try { made.push(() => 'try'); } finally { let f = 'F'; made.push(() => f); }
  return made;
}
out.push(otherHeads({ a: 1, b: 2 }).map(function (f) { return hot(f, 50); }).join(','));

console.log(out.join('\n'));
