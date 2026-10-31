// Wasmtime skips a type check that the operand's validated type or an earlier
// test of the same value already decides (vendored Cranelift, cast_facts.rs),
// and the late cleanup turns casts of nullable locals and fields to their own
// type into null tests (docs/cast-elision.md). Each case runs values of
// changing types through the same code, so a check that was skipped wrongly
// would treat one type as another.
function eq(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + String(actual) + ' !== ' + String(expected));
}
function throws(type, f, label) {
  try { f(); } catch (e) { eq(e instanceof type, true, label + ' (' + e + ')'); return; }
  throw new Error(label + ': no exception');
}

var values = [0, 1.5, -0, NaN, 'a', '', 'ab', true, false, null, undefined, {}, [], [1, 2], Symbol.iterator,
  10n, function f() {}, new String('a'), new Number(1), 2147483647, -2147483648, 1e21];

// strict_equal, loose equality and comparisons test both operands' types.
var same = 0, loose = 0, less = 0;
for (var i = 0; i < values.length; i++) {
  for (var j = 0; j < values.length; j++) {
    var a = values[i], b = values[j];
    if (a === b) same++;
    if (typeof a !== 'symbol' && typeof b !== 'symbol') {
      if (a == b) loose++;
      try { if (a < b) less++; } catch (e) { eq(e instanceof TypeError, true, 'BigInt or symbol comparison'); }
    }
  }
}
eq(same, values.length + 1, 'strict equality pairs (NaN unequal to itself, 0 and -0 equal)');
eq(loose, 46, 'loose equality pairs');
eq(less, 88, 'less-than pairs');

// One variable that changes type inside a loop: the tests at the top of each
// iteration see a new value.
function describe(list) {
  var out = [];
  var v = list[0];
  for (var k = 0; k < list.length; k++) {
    if (typeof v === 'number') out.push('n' + (v + 1));
    else if (typeof v === 'string') out.push('s' + v.length);
    else if (v && typeof v === 'object') out.push('o' + Object.keys(v).length);
    else out.push('x' + String(v));
    v = list[k + 1];
  }
  return out.join(',');
}
eq(describe([1, 'abc', { p: 1, q: 2 }, null, 2, undefined, 'z']), 'n2,s3,o2,xnull,n3,xundefined,s1', 'type-changing loop');

// Property reads on primitives and objects through the same site.
function lengths(list) {
  var total = 0;
  for (var k = 0; k < list.length; k++) {
    var length = list[k].length;
    total += typeof length === 'number' ? length : 100;
  }
  return total;
}
eq(lengths(['abc', [1, 2], { length: 5 }, function (a, b) {}, new String('xy'), {}]), 114, 'length reads');

// Guards that return early, then reads that rely on them.
function guarded(x) {
  if (typeof x !== 'object' || x === null) return 'not object';
  if (!Array.isArray(x)) return 'object ' + Object.keys(x).join('');
  return 'array ' + x.length + ' ' + x[x.length - 1];
}
eq(guarded(1), 'not object', 'guard number');
eq(guarded(null), 'not object', 'guard null');
eq(guarded({ a: 1, b: 2 }), 'object ab', 'guard object');
eq(guarded([1, 2, 3]), 'array 3 3', 'guard array');

// A test inside try whose value is used after the catch.
function afterCatch(x) {
  var seen = 'none';
  try {
    if (typeof x === 'string') seen = 'string';
    x.missing.property;
  } catch (e) {
    seen += ' caught';
  }
  return seen + ' ' + typeof x;
}
eq(afterCatch('s'), 'string caught string', 'string through catch');
eq(afterCatch(1), 'none caught number', 'number through catch');
eq(afterCatch({ missing: { property: 1 } }), 'none object', 'object without throw');

// Casts that must still fail.
throws(TypeError, function () { Symbol.prototype.toString.call({}); }, 'Symbol method on object');
throws(TypeError, function () { Map.prototype.get.call(new Set(), 1); }, 'Map method on Set');
throws(TypeError, function () { BigInt.prototype.toString.call(1); }, 'BigInt method on number');
throws(TypeError, function () { new Uint8Array(4).set.call([], [1]); }, 'TypedArray method on array');

// Array element reads and writes near both ends, in runtime and program code.
var array = [];
for (var k = 0; k < 1000; k++) array.push(k % 7);
var sum = 0;
for (var k = 0; k < array.length; k++) sum += array[k];
eq(sum, 2997, 'array sum');
eq(array[999], 5, 'last element');
eq(array[1000], undefined, 'past the end');
eq(array[-1], undefined, 'negative index');
array.length = 3;
eq(array.join(), '0,1,2', 'truncated');
var text = '';
for (var k = 0; k < 300; k++) text += String.fromCharCode(97 + (k % 26));
eq(text.charCodeAt(299), 97 + (299 % 26), 'string end');
eq(text.indexOf('zab'), 25, 'string search');
eq(text.split('a').length, 13, 'string split');
var map = new Map();
for (var k = 0; k < 200; k++) map.set(k % 2 ? 'k' + k : k, k);
eq(map.get('k199'), 199, 'map string key');
eq(map.get(198), 198, 'map number key');
eq(map.size, 200, 'map size');
