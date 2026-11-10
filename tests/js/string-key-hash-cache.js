// Strings cache their hash after the first use as a key; the cached value
// must agree with equal text built any other way (ropes, owner appends,
// slices, two-byte units, literals) and survive flattening.
var out = [];
var base = '';
for (var i = 0; i < 40; i++) base += 'abcdefghij'.charAt(i % 10);
var o = {};
o[base] = 1;
var again = base.slice(0, 20) + base.slice(20);   // equal text, another String
out.push(o[again], o[base], again in o);
var grown = base + '!';                           // appends into base's buffer
o[grown] = 2;
out.push(o[base], o[grown], o[base + '!'], Object.keys(o).length);
// A rope used as a key, then the same text flat.
var left = 'x'.repeat(70), right = 'y'.repeat(70);
var rope = left + right;
o[rope] = 3;
out.push(o['x'.repeat(70) + 'y'.repeat(70)], o[rope], rope.length);
// Two-byte keys hash as their one-byte equivalents would when equal text.
var wide = 'été' + '中';
o[wide] = 4;
out.push(o['été中'], o[wide.slice(0, 3) + wide.slice(3)]);
// Map and Set keys share the hash.
var m = new Map();
m.set(base, 'b'); m.set(rope, 'r'); m.set(wide, 'w');
out.push(m.get(again), m.get('x'.repeat(70) + 'y'.repeat(70)), m.get('été中'), m.has(base + '?'));
var s = new Set([base, again, grown]);
out.push(s.size);
// Enumerated keys reused as keys.
var src = { alpha: 1, beta: 2, gamma: 3, delta: 4 }, copy = {};
for (var r = 0; r < 3; r++) for (var k in src) copy[k] = (copy[k] || 0) + src[k];
out.push(JSON.stringify(copy));
var names = Object.keys(src), sum = 0;
for (var r = 0; r < 100; r++) for (var j = 0; j < names.length; j++) sum += src[names[j]];
out.push(sum);
// Many distinct short keys (some hash to the same slots).
var d = {};
for (var n = 0; n < 2000; n++) d['k' + (n % 997)] = n;
var total = 0;
for (var key in d) total += d[key];
out.push(Object.keys(d).length, total);
print(out.join(','));
