// A WeakMap or WeakSet that dies before its keys must not leave entries behind,
// and its slot can be reused by a new collection without that collection ever
// seeing the old entries. JAWSM.collectGarbage forces a collection.
function check(value, label) { if (!value) throw new Error(label); }
function same(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + String(actual) + ' !== ' + String(expected));
}
var collect = JAWSM.collectGarbage;

// A dead collection's entries are not inherited by a collection that reuses its slot.
var key = {}, other = {};
(function () { var dead = new WeakSet(); dead.add(key); dead.add(other); })();
collect();
var reused = new WeakSet();
same(reused.has(key), false, 'a new set does not inherit a dead one\'s entries (before it stores anything)');
reused.add(other);
same(reused.has(key), false, 'nor after storing another key');
same(reused.has(other), true, 'its own entry');
reused.add(key);
same(reused.has(key), true, 'a key the dead collection also held');
same(reused.delete(key), true, 'delete finds the live entry');
same(reused.delete(key), false, 'and not the dead one');

// Entries of collections that are still alive survive any number of purges.
var live = [], keys = [];
for (var i = 0; i < 30; i++) keys.push(i % 3 === 0 ? [] : i % 3 === 1 ? function () {} : {});
for (var i = 0; i < 12; i++) {
  var map = new WeakMap();
  for (var j = 0; j < keys.length; j++) if ((i + j) % 4 !== 0) map.set(keys[j], i * 100 + j);
  live.push(map);
}
for (var round = 0; round < 40; round++) {
  (function () {
    for (var c = 0; c < 25; c++) {
      var transient = c % 2 ? new WeakSet() : new WeakMap();
      for (var j = round % 5; j < keys.length; j += 3) transient.add ? transient.add(keys[j]) : transient.set(keys[j], j);
    }
  })();
  if (round % 3 === 0) collect();
  for (var i = 0; i < live.length; i++) {
    for (var j = 0; j < keys.length; j++) {
      var expected = (i + j) % 4 !== 0 ? i * 100 + j : undefined;
      same(live[i].get(keys[j]), expected, 'live entry round ' + round + ' map ' + i + ' key ' + j);
    }
  }
}

// Randomized: collections come and go while the keys stay; compare with Map models.
var seed = 987654321;
function random(n) { seed = (seed * 1103515245 + 12345) & 0x7fffffff; return seed % n; }
var pool = [];
for (var i = 0; i < 24; i++) pool.push(i % 3 === 0 ? [] : i % 3 === 1 ? function () {} : Symbol('k' + i));
var slots = [];
for (var i = 0; i < 16; i++) slots.push(null);
for (var step = 0; step < 4000; step++) {
  var s = random(slots.length), entry = slots[s], k = pool[random(pool.length)], op = random(9);
  if (entry === null || op === 0) {
    slots[s] = { model: new Map(), real: new WeakMap() };       // replaces (drops) the old pair
  } else if (op <= 3) {
    entry.model.set(k, step); entry.real.set(k, step);
  } else if (op === 4) {
    same(entry.real.delete(k), entry.model.delete(k), 'delete at ' + step);
  } else if (op === 5) {
    same(entry.real.has(k), entry.model.has(k), 'has at ' + step);
  } else if (op === 6) {
    same(entry.real.get(k), entry.model.get(k), 'get at ' + step);
  } else if (op === 7) {
    collect();
  } else {
    var fresh = new WeakSet(); fresh.add(k); same(fresh.has(k), true, 'fresh set at ' + step);
  }
}
for (var s = 0; s < slots.length; s++) {
  if (slots[s] === null) continue;
  for (var j = 0; j < pool.length; j++) same(slots[s].real.get(pool[j]), slots[s].model.get(pool[j]), 'final ' + s + ',' + j);
}

// A key used by thousands of short-lived collections still has a small, correct table.
var hub = {};
for (var round = 0; round < 30; round++) {
  (function () { for (var c = 0; c < 200; c++) new WeakSet([hub]); })();
  collect();
}
var survivors = [];
for (var c = 0; c < 20; c++) { var w = new WeakMap(); w.set(hub, c); survivors.push(w); }
for (var c = 0; c < 20; c++) same(survivors[c].get(hub), c, 'survivor ' + c);
for (var c = 0; c < 20; c += 2) survivors[c].delete(hub);
for (var c = 0; c < 20; c++) same(survivors[c].has(hub), c % 2 === 1, 'after deletes ' + c);
