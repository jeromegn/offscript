function assertEq(actual, expected, msg) {
  if (actual !== expected) {
    throw new Error((msg || 'assertEq') + ': expected ' + expected + ', got ' + actual);
  }
}

// 1. Polymorphic length reads (Array, String, StaticString, ArgumentsObject, Object, TypedArray)
function getLen(x) { return x.length; }
function getLenSplit(x) { return x.length + 1; }
function argsPlain(a, b, c) { return getLen(arguments) * 10 + getLenSplit(arguments); }
function argsModified(a, b) {
  arguments.length = 9;
  return getLen(arguments) * 10 + getLenSplit(arguments);
}

var dynStr = 'abc' + 'defg';
var arr = [1, 2, 3, 4, 5];
var u8 = new Uint8Array(12);
var f64 = new Float64Array(6);
var objLen = { length: 17 };
var objLenGetter = {};
Object.defineProperty(objLenGetter, 'length', { get: function () { return 23; } });

for (var r = 0; r < 150; r++) {
  assertEq(getLen(arr), 5, 'len-arr');
  assertEq(getLenSplit(arr), 6, 'lensplit-arr');
  assertEq(getLen('hello'), 5, 'len-static');
  assertEq(getLenSplit('hello'), 6, 'lensplit-static');
  assertEq(getLen(dynStr), 7, 'len-str');
  assertEq(getLenSplit(dynStr), 8, 'lensplit-str');
  assertEq(argsPlain(1, 2, 3), 34, 'len-args');
  assertEq(argsModified(1, 2), 90 + 10, 'len-args-mod');
  assertEq(getLen(objLen), 17, 'len-obj');
  assertEq(getLenSplit(objLen), 18, 'lensplit-obj');
  assertEq(getLen(objLenGetter), 23, 'len-getter');
  assertEq(getLenSplit(objLenGetter), 24, 'lensplit-getter');
  assertEq(getLen(u8), 12, 'len-u8');
  assertEq(getLenSplit(f64), 7, 'lensplit-f64');
}

// 2. Computed element reads & stores with edge-case keys
function readAt(a, k) { return a[k]; }
function writeAt(a, k, v) { a[k] = v; }

var nums = [10, 20, 30, 40];
var boxed = ['a', 'b', 'c', 'd'];
var holey = [1, , 3];
var negZero = -0;

for (var r = 0; r < 150; r++) {
  assertEq(readAt(nums, 0), 10, 'nums-0');
  assertEq(readAt(nums, negZero), 10, 'nums-neg0');
  assertEq(readAt(nums, 3), 40, 'nums-3');
  assertEq(readAt(nums, -1), undefined, 'nums-neg1');
  assertEq(readAt(nums, 1.5), undefined, 'nums-frac');
  assertEq(readAt(nums, NaN), undefined, 'nums-nan');
  assertEq(readAt(nums, Infinity), undefined, 'nums-inf');
  assertEq(readAt(nums, 2147483647), undefined, 'nums-imax');
  assertEq(readAt(nums, 2147483648), undefined, 'nums-i32ovf');
  assertEq(readAt(nums, '2'), 30, 'nums-str2');
  assertEq(readAt(boxed, negZero), 'a', 'boxed-neg0');
  assertEq(readAt(boxed, 2), 'c', 'boxed-2');
  assertEq(readAt(holey, 1), undefined, 'holey-1');
  assertEq(readAt(holey, 5), undefined, 'holey-oob');
}

// Stores via -0, integer, and boxed values
writeAt(nums, negZero, 111);
assertEq(nums[0], 111, 'write-neg0');
writeAt(nums, 1, 222);
assertEq(nums[1], 222, 'write-num1');
writeAt(boxed, negZero, 'AA');
assertEq(boxed[0], 'AA', 'write-boxed-neg0');

// Array prototype hole invalidation
Array.prototype[1] = 999;
assertEq(readAt(holey, 1), 999, 'hole-proto');
delete Array.prototype[1];
assertEq(readAt(holey, 1), undefined, 'hole-proto-deleted');

// 3. Computed string/symbol keys on compact objects of sizes 0..64 (exercises fs_compact_slot + general path)
var sym = Symbol('s');
var bags = [];
for (var n of [0, 1, 2, 3, 4, 5, 8, 16, 40, 64]) {
  var b = {};
  for (var i = 0; i < n; i++) b['k' + i] = i + 1;
  bags.push({ n: n, obj: b });
}
for (var r = 0; r < 50; r++) {
  for (var b of bags) {
    if (b.n > 0) {
      assertEq(readAt(b.obj, 'k0'), 1, 'slot-k0-' + b.n);
      assertEq(readAt(b.obj, 'k' + (b.n - 1)), b.n, 'slot-klast-' + b.n);
    }
    assertEq(readAt(b.obj, 'missing_key'), undefined, 'slot-miss-' + b.n);
    assertEq(readAt(b.obj, 'k' + b.n), undefined, 'slot-miss-n-' + b.n);
  }
}
var symObj = { a: 1 };
symObj[sym] = 42;
assertEq(readAt(symObj, sym), 42, 'sym-key');
var npObj = Object.create(null);
npObj.alpha = 123;
assertEq(readAt(npObj, 'alpha'), 123, 'null-proto-computed');
assertEq(readAt(npObj, 'beta'), undefined, 'null-proto-computed-miss');
