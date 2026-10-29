function check(value, label) { if (!value) throw new Error(label); }
function throwsType(fn, label) {
  try { fn(); } catch (error) { check(error instanceof TypeError, label + ' is a TypeError'); return; }
  throw new Error(label + ' should throw');
}

// sort: numeric default, NaN last, -0 before +0, comparator order, duplicate keys.
check(new Float64Array([3, 1, 2]).sort().join(',') === '1,2,3', 'sort numeric default');
var nan = new Float64Array([NaN, 2, -0, 0, 1]).sort();
check(nan[0] === 0 && nan[0] === -0 && 1 / nan[0] === -Infinity && nan[1] === 0 && 1 / nan[1] === Infinity && nan[2] === 1 && nan[3] === 2 && isNaN(nan[4]), 'sort NaN and signed zero');
check(new Int8Array([3, 1, 2]).sort(function (a, b) { return b - a; }).join(',') === '3,2,1', 'sort comparator');
check(new BigInt64Array([3n, -1n, 2n]).sort().join(',') === '-1,2,3', 'BigInt sort default');
check(new Int8Array([2, 1, 2, 1]).sort(function (a, b) { return a - b; }).join(',') === '1,1,2,2', 'sort with duplicate keys');
var big = new Int32Array(40);
for (var i = 0; i < 40; i++) big[i] = (i * 17) % 40;
big.sort(function (a, b) { return a - b; });
for (var j = 0; j < 40; j++) check(big[j] === j, 'merge sort order ' + j);
throwsType(function () { new Int8Array([1]).sort(null); }, 'sort null comparator');
throwsType(function () { new Int8Array([1]).toSorted({}); }, 'toSorted non-callable comparator');

// toSorted leaves the receiver alone and uses the default constructor.
var source = new Int16Array([3, 1, 2]);
var sorted = source.toSorted();
check(sorted.join(',') === '1,2,3' && source.join(',') === '3,1,2', 'toSorted copy');
check(sorted.constructor === Int16Array, 'toSorted same type');
