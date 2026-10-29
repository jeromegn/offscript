function check(value, label) { if (!value) throw new Error(label); }
function throwsType(fn, label) {
  try { fn(); } catch (error) { check(error instanceof TypeError, label + ' is a TypeError'); return; }
  throw new Error(label + ' should throw');
}

var s = new Float64Array([3, 1, 2]);
var seen = [];
var forEachResult = s.forEach(function (v, i, o) { seen.push(v + ':' + i + ':' + (o === s)); });
check(forEachResult === undefined, 'forEach returns undefined');
check(seen[0] === '3:0:true' && seen[1] === '1:1:true' && seen[2] === '2:2:true', 'forEach order and arguments');
check(s.find(function (v) { return v < 3; }) === 1, 'find returns first match');
check(s.findIndex(function (v) { return v === 2; }) === 2, 'findIndex returns index');
check(s.findLast(function (v) { return v > 1; }) === 2, 'findLast scans from the end');
check(s.findLastIndex(function (v) { return v === 3; }) === 0, 'findLastIndex scans from the end');
check(s.findIndex(function () { return false; }) === -1, 'findIndex miss is -1');
check(s.find(function () { return false; }) === undefined, 'find miss is undefined');

var big = new BigInt64Array([5n, -1n]);
check(big.find(function (v) { return v < 0n; }) === -1n, 'BigInt find');

var thisArgSeen;
s.forEach(function () { thisArgSeen = this; }, 'receiver');
check(thisArgSeen == 'receiver', 'forEach thisArg');

throwsType(function () { s.forEach(null); }, 'forEach non-callable');
throwsType(function () { s.find({}); }, 'find non-callable');

var mapped = new Int8Array([1, 2, 3, 4]).map(function (v) { return v * 2; });
check(mapped.constructor === Int8Array, 'map uses species default');
check(mapped[0] === 2 && mapped[3] === 8, 'map values');
var widened = new Uint8Array([300, 2]).map(function (v) { return v; });
check(widened[0] === 44 && widened[1] === 2, 'map converts with the target element type');

var filtered = new Int8Array([1, 2, 3, 4]).filter(function (v) { return v % 2 === 0; });
check(filtered.length === 2 && filtered[0] === 2 && filtered[1] === 4, 'filter keeps matches');

var bigMapped = new BigInt64Array([1n, 2n, 3n]).map(function (v) { return v * 10n; });
check(bigMapped[2] === 30n, 'BigInt map');
var bigFiltered = new BigInt64Array([1n, 2n, 3n]).filter(function (v) { return v > 1n; });
check(bigFiltered.length === 2, 'BigInt filter');

var floats = new Float32Array([0.5, 1.5]).map(function (v) { return v + 1; });
check(floats[1] === 2.5, 'Float32 map');

var short = new Int8Array(3);
short.constructor = {};
short.constructor[Symbol.species] = function () { return new Int8Array(0); };
throwsType(function () { short.map(function () { return 1; }); }, 'species result too small');

var mismatch = new Int8Array(2);
mismatch.constructor = {};
mismatch.constructor[Symbol.species] = function () { return new BigInt64Array(2); };
throwsType(function () { mismatch.filter(function () { return true; }); }, 'species content type mismatch');

var sliced = new Uint8Array([9, 8, 7]).slice(1);
check(sliced.length === 2 && sliced[0] === 8, 'slice still uses species');

// Every filter callback runs before the species result is created.
var callbackCount = 0;
var speciesAfterCallbacks = false;
var base = new Int8Array([1, 2, 3]);
base.constructor = {};
base.constructor[Symbol.species] = function (n) {
  speciesAfterCallbacks = callbackCount === 3;
  return new Int8Array(n);
};
base.filter(function () { callbackCount++; return true; });
check(speciesAfterCallbacks, 'filter creates species after callbacks');
