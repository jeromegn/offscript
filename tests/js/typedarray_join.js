function check(value, label) { if (!value) throw new Error(label); }
function throwsType(fn, label) {
  try { fn(); } catch (error) { check(error instanceof TypeError, label + ' is a TypeError'); return; }
  throw new Error(label + ' should throw');
}

check(new Int8Array([1, 2, 3]).join() === '1,2,3', 'default separator is a comma');
check(new Int8Array([1, 2, 3]).join('-') === '1-2-3', 'explicit separator');
check(new Int8Array([]).join() === '', 'empty array joins to an empty string');
check(new Int8Array([7]).join('-') === '7', 'single element has no separator');
check(new BigInt64Array([10n, -2n]).join(' ') === '10 -2', 'BigInt elements');
check(new Float64Array([0.5, NaN]).join('|') === '0.5|NaN', 'float elements');
check(new Int8Array([4, 5]).join(null) === '4null5', 'null separator is converted to a string');
check(new Int8Array([4, 5]).join(undefined) === '4,5', 'undefined separator uses the default');
throwsType(function () { Int8Array.prototype.join.call({}); }, 'join on a non-TypedArray receiver');
