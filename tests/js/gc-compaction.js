// Survivors interleaved with garbage must keep their contents and identity
// across collections that move them: with the mark-compact collector
// (FERROSCRIPT_GC=mark-compact, docs/gc-generational.md) every collection
// slides the live objects down over the dead ones, and with the copying
// collector it copies them. JAWSM.collectGarbage forces a collection.
function check(value, label) { if (!value) throw new Error(label); }
var collect = JAWSM.collectGarbage;

// Small objects: every third survives, the others die between them.
var kept = [];
for (var i = 0; i < 30000; i++) {
  var node = { id: i, label: 'n' + i, pair: [i, -i] };
  if (i % 3 === 0) kept.push(node);
}
collect();
var ok = true;
for (var i = 0; i < kept.length; i++) {
  var node = kept[i];
  if (node.id !== i * 3 || node.label !== 'n' + i * 3 || node.pair[1] !== -i * 3) ok = false;
}
print('interleaved survivors intact: ' + ok);

// Arrays of references larger than one bitmap word (64 granules, 512 bytes),
// separated by dead arrays, so that they move by less than their own size.
var big = [];
for (var round = 0; round < 40; round++) {
  var dead = new Array(50 + round);
  for (var j = 0; j < dead.length; j++) dead[j] = { dead: j };
  var live = new Array(150 + round);
  for (var j = 0; j < live.length; j++) live[j] = { round: round, j: j };
  big.push(live);
}
collect();
collect();
var bigOk = true;
for (var round = 0; round < big.length; round++) {
  var live = big[round];
  if (live.length !== 150 + round) bigOk = false;
  for (var j = 0; j < live.length; j++) {
    if (live[j].round !== round || live[j].j !== j) bigOk = false;
  }
}
print('large arrays intact: ' + bigOk);

// A cycle reachable only through a closure, and one that becomes garbage.
function ring(n) {
  var first = { n: 0 }, last = first;
  for (var i = 1; i < n; i++) { var next = { n: i, prev: last }; last.next = next; last = next; }
  last.next = first; first.prev = last;
  return function () { return first; };
}
var held = ring(1000);
(function () { ring(5000); })();
for (var k = 0; k < 3; k++) {
  var churn = [];
  for (var i = 0; i < 20000; i++) churn.push({ i: i });
  collect();
}
var walk = held(), steps = 0, ringOk = true;
do {
  if (walk.next.prev !== walk) ringOk = false;
  walk = walk.next; steps++;
} while (walk !== held() && steps <= 1000);
print('ring of 1000 intact: ' + (ringOk && steps === 1000));

// Identity survives moves: Map keys, WeakMap keys and object comparison.
var keys = [], map = new Map(), weak = new WeakMap();
for (var i = 0; i < 2000; i++) {
  var key = { k: i };
  (function () { var garbage = [{}, {}, {}]; })();
  keys.push(key); map.set(key, i); weak.set(key, -i);
}
collect();
var identityOk = true;
for (var i = 0; i < keys.length; i++) {
  if (map.get(keys[i]) !== i || weak.get(keys[i]) !== -i) identityOk = false;
}
print('map and weak map keys found after moving: ' + identityOk);

// A WeakRef whose target stays strongly held elsewhere.
var target = { name: 'target' }, ref = new WeakRef(target);
collect();
check(ref.deref() === target, 'WeakRef target');
print('weak ref target: ' + ref.deref().name);

// Strings and numbers that survive many collections in a growing structure.
var log = [];
for (var i = 0; i < 200; i++) {
  log.push('entry ' + i + ' ' + (i * 1.5));
  for (var j = 0; j < 500; j++) var junk = { j: j, s: 'junk' + j };
  if (i % 50 === 0) collect();
}
print(log[0] + ' | ' + log[199] + ' | ' + log.length);
