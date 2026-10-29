function check(value, label) { if (!value) throw new Error(label); }
function expectTypeError(fn, label) {
    try { fn(); throw new Error(label + ' should throw'); }
    catch (error) { check(error instanceof TypeError, label + ' TypeError'); }
}

var TypedArray = Object.getPrototypeOf(Int8Array);
check(typeof TypedArray.from === 'function', 'from is installed on %TypedArray%');
check(typeof TypedArray.of === 'function', 'of is installed on %TypedArray%');
check(Int8Array.from === TypedArray.from, 'from is inherited by constructors');
check(Float64Array.of === TypedArray.of, 'of is inherited by constructors');
check(!Object.prototype.hasOwnProperty.call(Int8Array, 'from'), 'from is not an own constructor property');
check(TypedArray.from.length === 1 && TypedArray.of.length === 0, 'from and of lengths');
expectTypeError(function() { new TypedArray.from([]); }, 'from is not a constructor');
expectTypeError(function() { new TypedArray.of(); }, 'of is not a constructor');

var a = Int8Array.from([1, 2, 300]);
check(a instanceof Int8Array && a.length === 3 && a[0] === 1 && a[2] === 44, 'iterable source converts values');

var b = Float64Array.from({length: 3, 0: '1.5', 1: 2, 2: 3}, function(v, i) { return v * 2 + i; });
check(b.length === 3 && b[0] === 3 && b[1] === 5 && b[2] === 8, 'array-like source with mapper');

var holder = {}, seenThis;
Int8Array.from([1], function() { seenThis = this; }, holder);
check(seenThis === holder, 'mapper receives thisArg');

var c = Uint8Array.of(1, 2, 3, 256);
check(c.length === 4 && c[3] === 0, 'of stores each argument');

var big = BigInt64Array.from([1n, 2n]);
check(big.length === 2 && big[1] === 2n, 'BigInt source');

check(Int8Array.from(new Set([4, 5]))[1] === 5, 'iterable Set source');
check(Int16Array.from('ab').length === 2, 'string source is iterable');
check(Int8Array.from([1], undefined).length === 1, 'undefined mapper means no mapping');

expectTypeError(function() { Int8Array.from([1], null); }, 'null mapper');
expectTypeError(function() { Int8Array.from(null); }, 'null source');
expectTypeError(function() { Int8Array.from(); }, 'missing source');
expectTypeError(function() { TypedArray.from.call(Math.max, []); }, 'non-constructor receiver');
expectTypeError(function() { TypedArray.of.call({}, 1); }, 'of non-constructor receiver');

var lengths = [];
function Custom(length) { lengths.push(length); return new Int8Array(length); }
var custom = TypedArray.from.call(Custom, [5, 6]);
check(custom[0] === 5 && custom[1] === 6, 'custom constructor result is filled');
check(lengths.length === 1 && lengths[0] === 2, 'custom constructor receives the length');

function Small() { return new Int8Array(1); }
expectTypeError(function() { TypedArray.from.call(Small, [1, 2]); }, 'result shorter than source');
