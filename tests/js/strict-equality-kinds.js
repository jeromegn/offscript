// `===`, `!==` and `typeof` comparisons (src/equality.rs, and the
// compiler's typeof and immediate-literal forms): every operand kind.
function check(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + String(actual) + ' !== ' + String(expected));
}
function same(a, b) { return a === b; }
function differ(a, b) { return a !== b; }
var o = {}, p = {}, arr = [], fn = function () {}, sym = Symbol('s');
var built = 'ab'; built += 'cd';
var rope = 'x'.repeat(40) + built + 'y'.repeat(40);
var values = [undefined, null, true, false, 0, -0, 1.5, NaN, Infinity, 'abcd', built, '', o, p, arr, fn, sym, 10n, 10n * 1n, rope];
var expected = [
  // each pair (i, j) with i <= j that is strictly equal
  '0,0', '1,1', '2,2', '3,3', '4,4', '4,5', '5,5', '6,6', '8,8', '9,9', '9,10', '10,10', '11,11', '12,12',
  '13,13', '14,14', '15,15', '16,16', '17,17', '17,18', '18,18', '19,19'
];
var found = [];
for (var i = 0; i < values.length; i++) {
  for (var j = i; j < values.length; j++) {
    var eq = same(values[i], values[j]);
    check(same(values[j], values[i]), eq, 'symmetry ' + i + ',' + j);
    check(differ(values[i], values[j]), !eq, 'negation ' + i + ',' + j);
    if (eq) found.push(i + ',' + j);
  }
}
check(found.join(' '), expected.join(' '), 'equal pairs');
check(rope === 'x'.repeat(40) + 'abcd' + 'y'.repeat(40), true, 'rope against a flat string');
check(built === 'abcd', true, 'built string against a literal');
check('abcd' === built, true, 'literal against a built string');
check(built !== 'abce', true, 'different text of the same length');

// Literal operands: undefined, null and booleans, in both positions.
for (i = 0; i < values.length; i++) {
  var v = values[i];
  check(v === undefined, i === 0, 'undefined ' + i);
  check(undefined !== v, i !== 0, 'undefined first ' + i);
  check(v === null, i === 1, 'null ' + i);
  check(null === v, i === 1, 'null first ' + i);
  check(v === true, i === 2, 'true ' + i);
  check(v !== false, i !== 3, 'false ' + i);
  check(v == null, i <= 1, 'loose null ' + i);
  check(v != undefined, i > 1, 'loose undefined ' + i);
  check(null == v, i <= 1, 'loose null first ' + i);
}
var shadow = (function (undefined) { return [1 === undefined, undefined === 1]; })(1);
check(shadow.join(), 'true,true', 'a parameter named undefined');
var order = [];
function mark(x) { order.push(String(x)); return x; }
check(mark(null) === mark(null), true, 'both operands evaluated');
check(order.join(), 'null,null', 'operand order');

// typeof against every name, in both orders, and against other strings.
var kinds = [[undefined, 'undefined'], [null, 'object'], [true, 'boolean'], [1, 'number'], ['s', 'string'],
  [built, 'string'], [fn, 'function'], [sym, 'symbol'], [1n, 'bigint'], [o, 'object'], [arr, 'object'],
  [new Proxy(fn, {}), 'function'], [new Proxy({}, {}), 'object'], [class {}, 'function'], [Math, 'object']];
var names = ['undefined', 'object', 'boolean', 'number', 'string', 'function', 'symbol', 'bigint', 'other', ''];
for (i = 0; i < kinds.length; i++) {
  var value = kinds[i][0], name = kinds[i][1];
  check(typeof value, name, 'typeof ' + i);
  check(typeof value === 'undefined', name === 'undefined', 'is undefined ' + i);
  check(typeof value === 'object', name === 'object', 'is object ' + i);
  check(typeof value == 'boolean', name === 'boolean', 'is boolean ' + i);
  check('number' === typeof value, name === 'number', 'is number ' + i);
  check(typeof value !== 'string', name !== 'string', 'is not string ' + i);
  check(typeof value === 'function', name === 'function', 'is function ' + i);
  check(typeof value != 'symbol', name !== 'symbol', 'is not symbol ' + i);
  check((typeof value) === 'bigint', name === 'bigint', 'is bigint ' + i);
  check(typeof value === 'other', false, 'other name ' + i);
  check(typeof value !== '', true, 'empty name ' + i);
  for (j = 0; j < names.length; j++) check(typeof value === names[j], names[j] === name, 'name ' + i + ',' + j);
}
check(typeof notDeclaredAnywhere === 'undefined', true, 'unresolvable name');
var reads = 0;
var holder = { get value() { reads++; return 'x'; } };
check(typeof holder.value === 'string', true, 'getter operand');
check(typeof holder.value === 'nonsense', false, 'getter operand, other name');
check(reads, 2, 'operand evaluated once per comparison');
var thrown = false;
try { typeof letLater === 'undefined'; } catch (e) { thrown = e instanceof ReferenceError; }
let letLater = 1;
check(thrown, true, 'typeof in the temporal dead zone throws');
(function () {
  'use strict';
  check(typeof this === 'undefined', true, 'strict undefined receiver');
  check(null !== undefined, true, 'strict null and undefined');
})();
print('ok');
