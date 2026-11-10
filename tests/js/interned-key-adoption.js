// Map-local keys (names longer than the runtime keeps) looked up with equal
// Strings of other objects: values, enumeration, deletion and JSON stay
// right whichever String object the map ends up holding.
var out = [];
function longKey(tag, n) { var s = tag; while (s.length < n) s += '-' + tag; return s; }
var cache = {};
var k1 = longKey('template', 300);
cache[k1] = 'first';
var k2 = '';
for (var i = 0; i < k1.length; i++) k2 += k1.charAt(i);    // equal, built by appending
var k3 = k1.slice(0, 150) + k1.slice(150);                  // equal rope
var big = 'x'.repeat(5000) + k1 + 'y'.repeat(5000);
var k4 = big.slice(5000, 5000 + k1.length);                 // equal view of a large text
out.push(cache[k2], cache[k3], cache[k4], k2 in cache, k4 in cache);
for (var r = 0; r < 5; r++) { cache[k2] = 'v' + r; out.push(cache[k1], cache[k4]); }
var keys = Object.keys(cache);
out.push(keys.length, keys[0] === k1, keys[0].length, keys[0].charAt(299));
var seen = 0;
for (var k in cache) if (k === k3) seen++;
out.push(seen, JSON.stringify(cache).length);
// Several long keys in one object (the interner's hash index).
var many = {};
for (var j = 0; j < 20; j++) many[longKey('key' + j, 100)] = j;
var sum = 0;
for (var j = 0; j < 20; j++) {
  var probe = '';
  var text = longKey('key' + j, 100);
  for (var c = 0; c < text.length; c++) probe += text.charAt(c);
  sum += many[probe];
  sum += many[probe];
}
out.push(sum, Object.keys(many).length);
delete cache[k3];
out.push(k1 in cache, Object.keys(cache).length, cache[k2]);
cache[k4] = 'again';
out.push(cache[k1], Object.keys(cache).length);
// Two-byte long keys.
var w1 = longKey('é中', 80), w2 = w1.slice(0, 40) + w1.slice(40);
var wide = {};
wide[w1] = 1;
out.push(wide[w2], wide[w2], w2 in wide);
print(out.join(','));
