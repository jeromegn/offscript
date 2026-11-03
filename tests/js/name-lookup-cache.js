// Computed keys found by their string value (fs_find_static_string's cache):
// the same strings again, equal strings built anew, more strings than the
// cache holds, long strings, and keys that are runtime or program names.
var out = [];
var table = {};
var words = [];
for (var i = 0; i < 3000; i++) { words.push('w' + i); table['w' + i] = i; }
var sum = 0;
for (var round = 0; round < 3; round++) for (var i = 0; i < words.length; i++) sum += table[words[i]];
out.push(sum);
var rebuilt = 0;
for (var i = 0; i < 3000; i += 7) rebuilt += table['w' + String(i)];
out.push(rebuilt);
var long = 'x'.repeat(70), longer = 'y'.repeat(200);
table[long] = 'long'; table[longer] = 'longer';
out.push(table['x'.repeat(70)], table[longer], long in table, ('y'.repeat(199) + 'y') in table);
var names = ['length', 'constructor', 'toString', 'prototype', 'hasOwnProperty', 'w5', 'nope'];
var obj = {length: 3, prototype: 'p', w5: 'five'};
out.push(names.map(function (n) { return String(obj[n] === undefined ? 'undefined' : typeof obj[n]); }).join(','));
out.push(names.map(function (n) { return n in obj; }).join(','));
out.push(names.map(function (n) { return obj.hasOwnProperty(n); }).join(','));
for (var i = 0; i < 3; i++) delete obj[names[i]];
out.push(Object.keys(obj).join(','));
var dyn = {};
for (var i = 0; i < 2000; i++) dyn[String.fromCharCode(97 + (i % 26)) + i] = i;
var found = 0;
for (var i = 0; i < 2000; i++) if (dyn[String.fromCharCode(97 + (i % 26)) + i] === i) found++;
out.push(found);
var collide = {};
for (var i = 0; i < 4096; i++) collide['c' + i] = i;
var ok = true;
for (var r = 0; r < 2; r++) for (var i = 0; i < 4096; i++) if (collide['c' + i] !== i) ok = false;
out.push(ok);
console.log(out.join(' '));
