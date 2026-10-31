// Callback methods over numeric Arrays (docs/numeric-arrays.md): a small
// Array that callbacks keep visiting moves to cells on its third pass, and
// numeric stores restart the count. Values, holes, -0 and NaN survive.
function eq(actual, expected, message) {
  if (!Object.is(actual, expected)) throw new Error(message + ': ' + actual + ' !== ' + expected);
}
function same(actual, expected, message) { eq(JSON.stringify(actual), JSON.stringify(expected), message); }

var a = [];
for (var i = 0; i < 20; i++) a.push(i * 1.5);
delete a[3];
a[4] = -0;
a[5] = NaN;
for (var pass = 0; pass < 5; pass++) {
  var seen = [];
  a.forEach(function (x, k) { seen.push(k); });
  eq(seen.length, 19, 'forEach skips the hole, pass ' + pass);
  eq(a.map(function (x) { return x; })[4], -0, 'map keeps -0, pass ' + pass);
  eq(Number.isNaN(a.filter(function (x) { return x !== x; })[0]), true, 'filter keeps NaN, pass ' + pass);
  eq(3 in a, false, 'hole kept, pass ' + pass);
  eq(a.reduce(function (s, x) { return x === x ? s + x : s; }, 0), 285 - 4.5 - 6 - 7.5, 'reduce, pass ' + pass);
}
a[0] = 2; eq(a[0], 2, 'store after passes');
a[1] = 'x'; eq(a[1], 'x', 'string after passes');

var b = new Array(8).fill(0.25);
for (var round = 0; round < 6; round++) {
  eq(b.every(function (x) { return x > 0; }), true, 'every, round ' + round);
  b[round] = round + 0.25;
}
same(b, [0.25, 1.25, 2.25, 3.25, 4.25, 5.25, 0.25, 0.25], 'stores between passes');
eq(b.some(function (x) { return x === 5.25; }), true, 'some');
eq(b.find(function (x) { return x > 3; }), 3.25, 'find');
eq(b.findLastIndex(function (x) { return x > 3; }), 5, 'findLastIndex');
same(b.flatMap(function (x) { return x > 4 ? [x] : []; }), [4.25, 5.25], 'flatMap');

var big = new Array(5000);
for (var j = 0; j < big.length; j++) big[j] = j;
for (var pass2 = 0; pass2 < 4; pass2++) eq(big.reduce(function (s, x) { return s + x; }, 0), 12497500, 'large reduce');
var frozen = [1, 2, 3]; Object.freeze(frozen);
for (var pass3 = 0; pass3 < 4; pass3++) eq(frozen.map(function (x) { return x * 2; }).join(), '2,4,6', 'frozen map');
frozen[0] = 9; eq(frozen[0], 1, 'still frozen');
print('numeric array callbacks ok');
