// Dictionary-mode objects (many keys, deletions, re-additions) keep every
// lookup, miss and enumeration right through their indexes.
var d = {}, names = [];
for (var i = 0; i < 300; i++) { var k = (i % 3 ? 'key' : 'k_') + i; names.push(k); d[k] = i; }
for (var j = 0; j < 300; j += 7) delete d[names[j]];
for (var m = 0; m < 300; m += 14) d[names[m]] = -m;
var hits = 0, misses = 0, sum = 0;
for (var n = 0; n < names.length; n++) { if (names[n] in d) { hits++; sum += d[names[n]]; } else misses++; }
var absent = ['nope', 'key', 'k_', 'key300', 'toString' in d, d.hasOwnProperty('key1'), d.missing === undefined];
var proto = Object.create(d); proto.own = 1;
console.log(JSON.stringify([hits, misses, sum, absent, Object.keys(d).length, Object.keys(d).slice(0, 5), proto.key1, proto.k_3, proto.nope]));
