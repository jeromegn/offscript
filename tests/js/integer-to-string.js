// Integers of i32 range convert to strings without linear memory
// (fs_integer_string); everything else keeps the general conversion.
function check(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + String(actual) + ' !== ' + String(expected));
}
var cases = [[0, '0'], [-0, '0'], [7, '7'], [10, '10'], [-1, '-1'], [-10, '-10'], [255, '255'], [256, '256'],
  [2147483647, '2147483647'], [-2147483647, '-2147483647'], [-2147483648, '-2147483648'],
  [2147483648, '2147483648'], [4294967296, '4294967296'], [1.5, '1.5'], [-0.5, '-0.5'], [NaN, 'NaN'],
  [Infinity, 'Infinity'], [-Infinity, '-Infinity'], [1e21, '1e+21'], [1e-7, '1e-7'], [123456789012, '123456789012']];
for (var round = 0; round < 3; round++) {
  for (var i = 0; i < cases.length; i++) {
    var value = cases[i][0], text = cases[i][1];
    check('' + value, text, 'concatenation of ' + text);
    check('temporary' + value, 'temporary' + text, 'prefixed number');
    check(value + '界', text + '界', 'number with wide suffix');
    check(String(value), text, 'String of ' + text);
    check(`${value}`, text, 'template of ' + text);
    check(value.toString(), text, 'toString of ' + text);
    check(value + '', text, 'right concatenation of ' + text);
  }
}
check((255).toString(16), 'ff', 'radix 16');
check((-8).toString(2), '-1000', 'radix 2');
var keys = {};
for (var k = 0; k < 300; k++) keys['' + k] = k;
check(Object.keys(keys).length, 300, 'integer keys');
check(keys['299'], 299, 'integer key read');
// Concatenation of a string with a string or a Number skips ToPrimitive.
check(1 + '2', '12', 'number + string');
check('x' + 1.5 + 2, 'x1.52', 'string + numbers');
check(-0 + 'z', '0z', 'negative zero + string');
var order = [];
check('a' + { valueOf: function () { order.push('v'); return 3; } }, 'a3', 'object operand');
check({ toString: function () { order.push('t'); return 'o'; }, valueOf: undefined } + 'b', 'ob', 'object left operand');
check(order.join(), 'v,t', 'conversions');
var marker = Symbol('key');
function prefix(value) { return 'key' + value; }
function suffix(value) { return value + 'key'; }
for (var render of [prefix, suffix]) {
  var rejected = false;
  try { render(marker); } catch (e) { rejected = e instanceof TypeError; }
  check(rejected, true, 'symbol concatenation');
}
var built = '';
for (var j = 0; j < 100; j++) built += j;
check(built.length, 190, 'appended integers');
print('ok');
