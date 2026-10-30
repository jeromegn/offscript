// Number formatting in the runtime (docs/number-format.md): shortest
// round-trip digits (Ryu), exact toFixed / toPrecision / toExponential, and
// radix toString, with the boundary cases where implementations differ.
function check(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': expected ' + expected + ', got ' + actual);
}
function throwsName(fn, name, label) {
  try { fn(); } catch (e) { check(e.name, name, label); return; }
  throw new Error(label + ': no exception');
}

// Number::toString: the fewest digits that round-trip, then the closest.
var shortest = [
  [0.1, '0.1'], [0.1 + 0.2, '0.30000000000000004'], [1 / 3, '0.3333333333333333'],
  [5e-324, '5e-324'], [2.2250738585072014e-308, '2.2250738585072014e-308'],
  [1.7976931348623157e308, '1.7976931348623157e+308'], [123e-20, '1.23e-18'],
  [1e21, '1e+21'], [1e20, '100000000000000000000'], [123456789012345680000, '123456789012345680000'],
  [1e-6, '0.000001'], [1e-7, '1e-7'], [-1.5e-7, '-1.5e-7'], [2 ** 53 + 2, '9007199254740994'],
  [2 ** 60, '1152921504606847000'], [-0, '0'], [4.35, '4.35'], [0.000123, '0.000123'],
  // A power of two: 16 digits round-trip although the nearest 16-digit
  // value does not (QuickJS-NG prints 17).
  [2 ** -24, '5.960464477539063e-8'],
  [1280974377320.28125, '1280974377320.2812'],
];
for (var i = 0; i < shortest.length; i++) {
  check(String(shortest[i][0]), shortest[i][1], 'String(' + shortest[i][1] + ')');
  check(JSON.stringify([shortest[i][0]]), '[' + shortest[i][1] + ']', 'JSON ' + shortest[i][1]);
}

// toFixed: the exact value rounded, ties away from zero.
var fixed = [
  [1.005, 2, '1.00'], [1.45, 1, '1.4'], [1.55, 1, '1.6'], [2.5, 0, '3'], [0.5, 0, '1'], [-2.5, 0, '-3'], [-0, 2, '0.00'],
  [-1e-10, 3, '-0.000'], [0.1, 20, '0.10000000000000000555'], [123.456, 10, '123.4560000000'],
  [1e20, 2, '100000000000000000000.00'], [1e21, 2, '1e+21'], [0.000001, 7, '0.0000010'],
  [1234.5678, 0, '1235'], [5e-324, 3, '0.000'], [9007199254740993, 1, '9007199254740992.0'],
];
for (var f = 0; f < fixed.length; f++) check(fixed[f][0].toFixed(fixed[f][1]), fixed[f][2], fixed[f][0] + '.toFixed(' + fixed[f][1] + ')');
check((0.1).toFixed(100), '0.1000000000000000055511151231257827021181583404541015625000000000000000000000000000000000000000000000', 'toFixed(100)');
check((123.456).toFixed(), '123', 'toFixed()');

// toPrecision and toExponential.
var precision = [
  [123.456, 4, '123.5'], [0.00001, 1, '0.00001'], [1e-7, 1, '1e-7'], [123456789, 3, '1.23e+8'],
  [1e21, 5, '1.0000e+21'], [0, 3, '0.00'], [1e-11, 16, '9.999999999999999e-12'], [999.95, 4, '1000'], [999.85, 4, '999.9'],
  [99.95, 3, '100'], [5e-324, 3, '4.94e-324'], [0.000123, 2, '0.00012'], [123456, 6, '123456'], [123456, 5, '1.2346e+5'],
];
for (var p = 0; p < precision.length; p++) check(precision[p][0].toPrecision(precision[p][1]), precision[p][2], precision[p][0] + '.toPrecision(' + precision[p][1] + ')');
check((1 / 3).toPrecision(100).length, 102, 'toPrecision(100)');
check((123.456).toPrecision(), '123.456', 'toPrecision()');
var exponential = [
  [0, 2, '0.00e+0'], [123.456, 2, '1.23e+2'], [-0.00015, 1, '-1.5e-4'], [1.7976931348623157e308, 3, '1.798e+308'],
  [5e-324, 5, '4.94066e-324'], [1e21, 0, '1e+21'], [9.5, 0, '1e+1'],
];
for (var e = 0; e < exponential.length; e++) check(exponential[e][0].toExponential(exponential[e][1]), exponential[e][2], exponential[e][0] + '.toExponential(' + exponential[e][1] + ')');
check((123.456).toExponential(), '1.23456e+2', 'toExponential()');
check((0).toExponential(), '0e+0', '0.toExponential()');
check((-0.5).toExponential(), '-5e-1', '-0.5.toExponential()');
check((1280974377320.28125).toExponential(), '1.2809743773202812e+12', 'tie toExponential()');

// Step order and errors.
var log = [];
var argument = { valueOf: function () { log.push('valueOf'); return 2; } };
check((1.005).toFixed(argument), '1.00', 'coerced digits');
check(Infinity.toExponential(argument), 'Infinity', 'Infinity toExponential');
check(NaN.toPrecision(0), 'NaN', 'NaN before range check');
check(log.join(), 'valueOf,valueOf', 'argument coerced first');
throwsName(function () { (1).toFixed(101); }, 'RangeError', 'toFixed(101)');
throwsName(function () { (1).toFixed(-1); }, 'RangeError', 'toFixed(-1)');
throwsName(function () { (1).toPrecision(0); }, 'RangeError', 'toPrecision(0)');
throwsName(function () { (1).toExponential(Infinity); }, 'RangeError', 'toExponential(Infinity)');
throwsName(function () { Number.prototype.toFixed.call('1', 2); }, 'TypeError', 'string receiver');
throwsName(function () { new Number.prototype.toPrecision(); }, 'TypeError', 'not a constructor');
check(Number.prototype.toFixed.name + Number.prototype.toFixed.length, 'toFixed1', 'toFixed metadata');
check(Number.prototype.toExponential.name + Number.prototype.toPrecision.length, 'toExponential1', 'metadata');
check(Object.getOwnPropertyDescriptor(Number.prototype, 'toPrecision').enumerable, false, 'descriptor');
check(new Number(1.25).toFixed(1), '1.3', 'wrapper receiver');

// Radix: the fewest digits that round-trip, from the exact interval.
check((255.5).toString(16), 'ff.8', '255.5 hex');
check((-0.75).toString(2), '-0.11', '-0.75 binary');
check((0.5).toString(3), '0.1111111111111111111111111111111112', '0.5 base 3');
check((0.1).toString(2), '0.0001100110011001100110011001100110011001100110011001101', '0.1 binary');
check((0.1).toString(36), '0.3lllllllllm', '0.1 base 36');
check((Math.PI).toString(7), '3.066365143203613411', 'pi base 7');
check((2 ** 60).toString(3), '21200101122222021102111220121120000000', '2^60 base 3');
check((1e-7).toString(36), '0.000061oezo085tj', '1e-7 base 36');
check((123.456).toString(10), '123.456', 'radix 10');
console.log('ok');
