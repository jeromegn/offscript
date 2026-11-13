function same(actual, expected, label) {
  if (!Object.is(actual, expected)) throw new Error(label + ': ' + actual + ' != ' + expected);
}
function comparisons(receiver) {
  let result = '', i = 0;
  while (i < 3) {
    result += (i < receiver.length) + ',' + (i <= receiver.length) + ',';
    result += (i > receiver.length) + ',' + (i >= receiver.length) + ',';
    result += (i === receiver.length) + ',' + (i !== receiver.length) + ',';
    result += (i == receiver.length) + ',' + (i != receiver.length) + ';';
    i++;
  }
  return result;
}
function expected(value) {
  let result = '';
  for (let i = 0; i < 3; i++) {
    result += (i < value) + ',' + (i <= value) + ',';
    result += (i > value) + ',' + (i >= value) + ',';
    result += (i === value) + ',' + (i !== value) + ',';
    result += (i == value) + ',' + (i != value) + ';';
  }
  return result;
}
for (let i = 0; i < 40; i++) same(comparisons('ab'), expected(2), 'primitive length');
for (let value of [0, -0, 1.5, NaN, Infinity, -Infinity, undefined, null, '2', 2n, false, true]) {
  same(comparisons({length: value}), expected(value), 'ordinary length ' + String(value));
}
same(comparisons(new Uint8Array(2)), expected(2), 'typed length');
let reads = 0;
let changing = {get length() { return reads++ % 3; }};
let first = comparisons(changing);
same(reads, 24, 'one getter call per comparison');
reads = 0;
same(comparisons(changing), first, 'side effects repeat');
let conversions = 0;
let object = {valueOf: function() { conversions++; return 2; }};
let reference = expected(object);
conversions = 0;
same(comparisons({length: object}), reference, 'object coercion fallback');
same(conversions, 18, 'relational and loose equality coerce, strict equality does not');
let threw = false;
try { comparisons({length: Symbol('length')}); } catch (error) { threw = error instanceof TypeError; }
same(threw, true, 'Symbol relational fallback throws');
console.log('generic loop pair comparisons ok');
