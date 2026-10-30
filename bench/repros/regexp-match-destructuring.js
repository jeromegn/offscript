// A RegExp match result is an ordinary array, but iterating it gives undefined.
// m[1] and m.length are right; destructuring, spread, for-of and Array.from are not.
// Expected on a correct engine: nothing printed (every check passes).
var m = 'ab'.match(/(a)(b)/);
var failures = [];
var [x, y] = m;
if (x !== 'ab' || y !== 'a') failures.push('destructuring: ' + x + ', ' + y);
var spread = [...m];
if (spread.join() !== 'ab,a,b') failures.push('spread: ' + spread.join());
var seen = [];
for (var v of m) seen.push(v);
if (seen.join() !== 'ab,a,b') failures.push('for-of: ' + seen.join());
if (Array.from(m).join() !== 'ab,a,b') failures.push('Array.from: ' + Array.from(m).join());
var e = /(a)(b)/.exec('ab');
var [p, q] = e;
if (p !== 'ab' || q !== 'a') failures.push('exec result destructuring: ' + p + ', ' + q);
if (failures.length) throw new Error(failures.join('; '));
print('ok');
