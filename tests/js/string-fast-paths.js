// The one-byte fast paths of join, split, JSON quoting and equality.
function eq(actual, expected, message) {
  if (actual !== expected) throw new Error(message + ': ' + actual + ' !== ' + expected);
}

// join of dense all-string arrays reads the elements twice; anything else
// takes the general path.
eq(['a', 'b', 'c'].join(), 'a,b,c', 'join');
eq(['a', 'b', 'c'].join(''), 'abc', 'join, empty separator');
eq(['a', 'b'].join('--'), 'a--b', 'join, long separator');
eq(['x'.repeat(20), 'é'].join('|'), 'x'.repeat(20) + '|é', 'join, Latin-1');
eq(['a', '中'].join(), 'a,中', 'join, two-byte');
eq(['a', , 'c'].join(), 'a,,c', 'join, hole');
eq(['a', null, undefined, 1].join(), 'a,,,1', 'join, other values');
var only = 'only' + 'one';
eq([only].join() === only, true, 'join of one string');
Array.prototype[1] = 'P';
eq(['a', , 'c'].join(), 'a,P,c', 'join, inherited hole');
delete Array.prototype[1];

// split with one-unit and longer separators.
eq('a,b,,c'.split(',').join('|'), 'a|b||c', 'split');
eq('a,b,c'.split(',', 2).join('|'), 'a|b', 'split limit');
eq(',a,'.split(',').length, 3, 'split edges');
eq('a--b--c'.split('--').join('|'), 'a|b|c', 'split, long separator');
eq('中a中b'.split('中').join('|'), '|a|b', 'split, two-byte separator');
eq('abc'.split('中').length, 1, 'split, wide separator in one-byte text');

// JSON wrappers are template literals.
eq(JSON.stringify({a: [1, 'x', {b: null}], c: 'q"\n'}), '{"a":[1,"x",{"b":null}],"c":"q\\"\\n"}', 'JSON');
eq(JSON.stringify({a: [1, {b: 2}]}, null, 2), '{\n  "a": [\n    1,\n    {\n      "b": 2\n    }\n  ]\n}', 'JSON, indented');
eq(JSON.stringify([]) + JSON.stringify({}), '[]{}', 'JSON, empty');

// Equality across storage kinds, slices and literals.
eq('x'.slice(0, 0) === '', true, 'empty strings');
eq(('ab' + 'c') === ('a' + 'bc'), true, 'equal');
eq(('ab' + 'c') === ('ab' + 'd'), false, 'last unit differs');
eq(('k' + 1) === 'k1', true, 'string and literal');
eq('k1' === ('k' + 1), true, 'literal and string');
eq(('é' + 'x') === 'éx', true, 'Latin-1');
eq(('中' + 'a') === '中a', true, 'two-byte');
var long = 'q'.repeat(100);
eq(long.slice(10, 60) === long.slice(20, 70), true, 'slices');
eq(typeof 1 === 'number', true, 'typeof');
eq('1' === 1, false, 'string and number');

print('string fast paths ok');
