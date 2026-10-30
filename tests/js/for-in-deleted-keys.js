// A key deleted during for-in enumeration is not visited, for an object key
// and for an array index.
function check(value, label) { if (!value) throw new Error(label); }
var o = Object.create(null); o.aa = 1; o.ba = 2; o.ca = 3;
var acc = [];
for (var k in o) { delete o.ba; acc.push(k); }
check(acc.join() === 'aa,ca', 'deleted object key skipped: ' + acc.join());
var p = { x: 1, y: 2, z: 3 }; var seen = [];
for (var j in p) { if (j === 'x') { delete p.y; } seen.push(j); }
check(seen.join() === 'x,z', 'deleted later key skipped: ' + seen.join());
var a = [1, 2, 3]; var idx = [];
for (var i in a) { delete a[2]; idx.push(i); }
check(idx.join() === '0,1', 'deleted array index skipped: ' + idx.join());
var q = { m: 1, n: 2 }; var none = [];
for (var t in q) { none.push(t); }
check(none.join() === 'm,n', 'unchanged enumeration: ' + none.join());
