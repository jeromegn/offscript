// Map and Set iteration after deleting their oldest entries (queues, LRU
// eviction): new and live iterators, compaction, clear and re-adding.
var out = [];
var m = new Map();
for (var i = 0; i < 40; i++) m.set('k' + i, i);
var early = m.keys();
out.push(early.next().value);
for (i = 0; i < 30; i++) m.delete('k' + i);
out.push(m.keys().next().value, early.next().value, m.size);
m.delete('k31');
out.push(m.keys().next().value, early.next().value);
m.set('k0', 'again');
out.push(Array.from(m.keys()).join(','));
// LRU: evict the oldest, append the newest, many times (through compaction).
var lru = new Map();
for (i = 0; i < 50; i++) lru.set(i, i);
var evicted = 0;
for (i = 50; i < 2000; i++) { lru.delete(lru.keys().next().value); evicted++; lru.set(i, i); if (i % 7 === 0) { var v = lru.get(i - 10); lru.delete(i - 10); lru.set(i - 10, v); } }
var ks = Array.from(lru.keys());
out.push(lru.size, evicted, ks[0], ks[ks.length - 1], ks.slice(0, 5).join(','));
// A live iterator while the front is drained.
var s = new Set([1, 2, 3, 4, 5, 6]);
var seen = [];
for (var x of s) { seen.push(x); s.delete(x); if (x < 4) s.add(x + 10); }
out.push(seen.join(','), Array.from(s).join(','));
// forEach deleting the current entry.
var f = new Map([[1, 'a'], [2, 'b'], [3, 'c']]), order = [];
f.forEach(function (value, key, map) { order.push(key); map.delete(key); if (key === 1) map.set(4, 'd'); });
out.push(order.join(','), f.size);
// Delete the first, then clear and refill.
var c = new Set(['a', 'b', 'c']);
c.delete('a');
var it = c.values();
c.clear();
c.add('z');
out.push(it.next().value, Array.from(c).join(','), c.values().next().value);
// Delete everything then add.
var e = new Map([[1, 1], [2, 2]]);
e.delete(1); e.delete(2); e.set(3, 3);
out.push(Array.from(e.entries()).join(';'), e.keys().next().value);
print(out.join(' | '));
