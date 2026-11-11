// Array.from on Arrays, Sets and Maps through its fast paths, and every
// case that must keep the general algorithm.
function show(label, value) { console.log(label + ': ' + JSON.stringify(value)); }
var nums = [1, 2.5, 3], strs = ['a', 'b'], holes = [1, , 3];
var copy = Array.from(nums); copy[0] = 9;
show('copies', [Array.from(nums), Array.from(strs), copy, nums, Array.from(nums) !== nums]);
show('holes', [Array.from(holes), 1 in Array.from(holes), Array.from(new Array(2))]);
show('set and map', [Array.from(new Set([3, 1, 3])), Array.from(new Map([[1, 'a']])), Array.from(new Map([[1, 'a']]).keys())]);
show('mapper', Array.from(nums, function (x, i) { return x * 10 + i; }));
class MyArray extends Array {}
var mine = MyArray.from([1, 2]);
show('subclass', [mine instanceof MyArray, mine.length]);
show('other constructor', [Array.from.call(Object, [1, 2]) instanceof Array, JSON.stringify(Array.from.call(Object, [1, 2]))]);
var own = [1, 2]; own[Symbol.iterator] = function* () { yield 'own'; };
show('own iterator', Array.from(own));
Array.prototype[1] = 'inherited';
show('inherited hole', Array.from([0, , 2]));
delete Array.prototype[1];
var it = Array.prototype[Symbol.iterator];
Array.prototype[Symbol.iterator] = function* () { yield 'patched'; };
show('patched iterator', [Array.from([1, 2]), Array.from(new Set([5]))]);
Array.prototype[Symbol.iterator] = it;
show('restored', Array.from([7, 8]));
show('array-like', [Array.from({ length: 2, 0: 'x' }), Array.from('hé')]);
