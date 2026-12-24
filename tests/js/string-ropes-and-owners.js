// Ropes, in-place appends and their flattening (docs/strings.md).
function eq(actual, expected, message) {
  if (actual !== expected) throw new Error(message + ': ' + actual + ' !== ' + expected);
}

// A long `+=` chain: owner appends, flattened once by the final read.
var s = '';
for (var i = 0; i < 1000000; i++) s += 'x';
eq(s.length, 1000000, 'append length');
eq(s.charCodeAt(999999), 120, 'append last unit');

// Appending to a string that already gave up its spare capacity must not
// overwrite the first result.
var base = 'b'.repeat(100);
var first = base + 'y', second = base + 'z';
eq(first[100], 'y', 'first fork');
eq(second[100], 'z', 'second fork');
eq(base.length, 100, 'fork base unchanged');
var self = base + base;
eq(self.length, 200, 'self append');
eq(self.slice(99, 101), 'bb', 'self append join');

// Prepending builds a deep right-leaning rope; flattening is iterative.
var p = '';
for (var i = 0; i < 20000; i++) p = (i % 10) + p;
eq(p.length, 20000, 'prepend length');
eq(p[0], '9', 'prepend first');
eq(p[19999], '0', 'prepend last');

// Wrapping alternates sides of the rope.
var w = 'seed';
for (var i = 0; i < 3000; i++) w = '(' + w + ')';
eq(w.length, 6004, 'wrap length');
eq(w.slice(2998, 3006), '((seed))', 'wrap middle');

// A rope that shares a child on both sides (a DAG), read as a whole and
// through the shared child afterwards.
var piece = 'abcdefghij'.repeat(10);
var twice = piece + piece;
var four = twice + twice;
eq(four.length, 400, 'shared child length');
eq(four.indexOf('jabc'), 9, 'shared child search');
eq(twice.lastIndexOf('a'), 190, 'shared child read later');

// Mixed storage: one-byte Latin-1 and two-byte units in one rope.
var latin = 'é'.repeat(70);
var mixed = latin + '中' + latin;
eq(mixed.length, 141, 'mixed length');
eq(mixed.charCodeAt(70), 0x4e2d, 'mixed two-byte unit');
eq(mixed.charCodeAt(140), 0xe9, 'mixed Latin-1 unit');
var lone = 'a'.repeat(70) + '\ud800';
eq(lone.charCodeAt(70), 0xd800, 'lone surrogate kept');
eq(lone.isWellFormed(), false, 'lone surrogate detected');

var narrow = latin + 'hello'.repeat(40) + latin;
eq(narrow.isWellFormed(), true, 'Latin-1 rope is well formed');
eq(narrow.toWellFormed(), narrow, 'Latin-1 rope needs no repair');
eq(narrow.slice(20, 260).isWellFormed(), true, 'narrow slice');
var high = narrow + '\ud83c';
var low = '\udf19' + narrow;
eq((high + low).isWellFormed(), true, 'pair across rope leaves');
eq((high + narrow).toWellFormed(), narrow + '\ufffd' + narrow, 'repair high before narrow leaf');
eq(low.isWellFormed(), false, 'low before narrow leaf');
eq(low.toWellFormed(), '\ufffd' + narrow, 'repair low before narrow leaf');
eq((narrow + '\ud800').slice(-1).isWellFormed(), false, 'unpaired slice');

// Ropes as property keys, in comparisons and in templates.
var key = 'prop'.repeat(20);
var o = {};
o[key] = 1;
eq(o['pr' + 'op' + key.slice(4)], 1, 'rope property key');
eq(('m'.repeat(70) + 'a') < ('m'.repeat(70) + 'b'), true, 'rope comparison');
var name = 'n'.repeat(40);
var t = `<${name}>${s.length}</${name}>`;
eq(t, '<' + name + '>1000000</' + name + '>', 'template');
eq(`${''}`, '', 'empty template');
eq(`a${1}b${'c'}`, 'a1bc', 'short template');

// Many dynamic keys on one object use the hashed interner.
var map = {};
for (var i = 0; i < 3000; i++) map['k' + i] = i;
for (var i = 0; i < 3000; i++) eq(map['k' + i], i, 'dynamic key');
for (var i = 0; i < 3000; i += 2) delete map['k' + i];
for (var i = 0; i < 3000; i++) eq(map['k' + i], i % 2 ? i : undefined, 'after delete');
map['k0'] = 'again';
eq(map['k0'], 'again', 'reinsert');
eq(Object.keys(map)[0], 'k1', 'key order');
eq(Object.keys(map).length, 1501, 'key count');
var copy = Object.assign({}, map);
copy.extra = 1;
eq(copy.k2999, 2999, 'copied map');
eq(map.extra, undefined, 'copy isolation');

// Slices share large arrays and copy small pieces; either way they are
// independent values.
var text = 'The quick brown fox jumps over the lazy dog. '.repeat(1000);
var rest = text, words = 0;
while (rest.length) {
  var space = rest.indexOf(' ');
  if (space < 0) break;
  words++;
  rest = rest.slice(space + 1);
}
eq(words, 9000, 'slicing loop');
var head = text.substring(0, 40000);
eq(head.charCodeAt(39999), text.charCodeAt(39999), 'shared slice unit');
eq(text.substring(5, 10), 'uick ', 'copied slice');
var middle = text.slice(100, 300);
eq(middle === text.substr(100, 200), true, 'slice equality');
var extended = middle + '!';
eq(extended.length, 201, 'append to a slice');
eq(middle.length, 200, 'slice unchanged by append');
var keyed = {};
keyed[middle] = 3;
eq(keyed[text.slice(100, 300)], 3, 'slice as key');
var wide = '\u4e2d'.repeat(200) + 'abc';
eq(wide.slice(50, 203).charCodeAt(152), 99, 'two-byte slice');
eq(/lazy/.exec(text.slice(30, 100)).index, 5, 'RegExp on a slice');

print('string ropes ok');
