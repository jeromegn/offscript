function check(value, label) { if (!value) throw new Error(label); }

// Array.prototype and %TypedArray%.prototype carry exactly the standard string-keyed methods and
// properties; withdrawn or non-standard names (such as the former filterReject proposal) must not appear.
function sameNames(actual, expected, label) {
  var extra = actual.filter(function (name) { return expected.indexOf(name) < 0; });
  var missing = expected.filter(function (name) { return actual.indexOf(name) < 0; });
  check(extra.length === 0, label + ' has non-standard names: ' + extra.join(','));
  check(missing.length === 0, label + ' is missing names: ' + missing.join(','));
}

sameNames(Object.getOwnPropertyNames(Array.prototype), [
  'length', 'constructor', 'at', 'concat', 'copyWithin', 'entries', 'every', 'fill', 'filter', 'find',
  'findIndex', 'findLast', 'findLastIndex', 'flat', 'flatMap', 'forEach', 'includes', 'indexOf', 'join',
  'keys', 'lastIndexOf', 'map', 'pop', 'push', 'reduce', 'reduceRight', 'reverse', 'shift', 'slice',
  'some', 'sort', 'splice', 'toLocaleString', 'toReversed', 'toSorted', 'toSpliced', 'toString',
  'unshift', 'values', 'with'
], 'Array.prototype');

sameNames(Object.getOwnPropertyNames(Object.getPrototypeOf(Uint8Array.prototype)), [
  'constructor', 'buffer', 'byteLength', 'byteOffset', 'length', 'at', 'copyWithin', 'entries', 'every',
  'fill', 'filter', 'find', 'findIndex', 'findLast', 'findLastIndex', 'forEach', 'includes', 'indexOf',
  'join', 'keys', 'lastIndexOf', 'map', 'reduce', 'reduceRight', 'reverse', 'set', 'slice', 'some', 'sort',
  'subarray', 'toLocaleString', 'toReversed', 'toSorted', 'toString', 'values', 'with'
], '%TypedArray%.prototype');

check(!('filterReject' in Array.prototype), 'filterReject is not exposed');
