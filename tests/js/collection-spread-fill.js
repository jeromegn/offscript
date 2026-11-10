// Spreading Map and Set iterators and constructing them from Arrays.
function show(label, value) { console.log(label + ': ' + JSON.stringify(value)); }
var s = new Set([3, 1, 3, 2, -0, NaN, 'a', 1]);
show('set from array', [...s].map(String));
show('size', s.size);
for (var i = 0; i < 20; i++) s.add('x' + i);
for (var i = 0; i < 20; i += 3) s.delete('x' + i);
s.delete(1);
show('after deletes', [...s].map(String));
show('prefix and suffix', [0, ...s.values(), 'end'].length);
var it = s.values(); it.next(); it.next();
show('partly consumed', [...it].length);
show('consumed', [...it]);
var m = new Map([[1, 'a'], [2, 'b'], [1, 'c'], [3, 'd']]);
show('map entries', [...m]);
show('map keys', [...m.keys()]);
show('map values', [...m.values()]);
var big = []; for (var i = 0; i < 1000; i++) big.push(i % 600);
var bs = new Set(big);
show('big set', [bs.size, [...bs].length, [...bs][599], bs.has(599), bs.has(600)]);
show('empty', [[...new Set()], [...new Map()], new Set([]).size]);
s.clear();
show('cleared', [...s]);
// A getter on an Array.prototype index runs while the constructor reads a hole.
var log = [];
Object.defineProperty(Array.prototype, 2, { configurable: true, get: function () { log.push('getter'); return 'hole'; } });
var target = new Set([1, 2, , 4, 5, 1, 2, 4]);
show('hole with getter', [[...target].map(String), log]);
delete Array.prototype[2];
// A replaced Set iterator next is used by spread.
var SetIteratorPrototype = Object.getPrototypeOf(new Set().values());
var next = SetIteratorPrototype.next;
SetIteratorPrototype.next = function () { var r = next.call(this); if (!r.done) r.value = 'p' + r.value; return r; };
show('patched next', [...new Set([1, 2])]);
SetIteratorPrototype.next = next;
show('restored', [...new Set([1, 2])]);
