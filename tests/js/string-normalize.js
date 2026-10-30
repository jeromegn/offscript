// String.prototype.normalize: NFC, NFD, NFKC and NFKD of non-ASCII text, with
// the specification's argument validation. Expected values come from the
// Unicode 17 normalization conformance data.
function check(value, label) { if (!value) throw new Error(label); }
function same(actual, expected, label) {
  if (actual !== expected) {
    var units = [];
    for (var i = 0; i < actual.length && i < 24; i++) units.push(actual.charCodeAt(i).toString(16));
    throw new Error(label + ': got ' + units.join(' '));
  }
}
function throwsAs(type, fn, label) {
  try { fn(); } catch (e) { check(e instanceof type, label + ' threw ' + e); return; }
  throw new Error(label + ' did not throw');
}

// [input, NFC, NFD, NFKC, NFKD]
var table = [
  // Composed and decomposed Latin.
  ['café', 'café', 'café', 'café', 'café'],
  ['café', 'café', 'café', 'café', 'café'],
  ['ṩ', 'ṩ', 'ṩ', 'ṩ', 'ṩ'],
  ['ṩ', 'ṩ', 'ṩ', 'ṩ', 'ṩ'],
  ['Å', 'Å', 'Å', 'Å', 'Å'],
  ['Å', 'Å', 'Å', 'Å', 'Å'],
  ['ệ', 'ệ', 'ệ', 'ệ', 'ệ'],
  ['ệ', 'ệ', 'ệ', 'ệ', 'ệ'],
  ['ᾀ', 'ᾀ', 'ᾀ', 'ᾀ', 'ᾀ'],
  ['ạ́', 'ạ́', 'ạ́', 'ạ́', 'ạ́'],
  ['ḍ̇', 'ḍ̇', 'ḍ̇', 'ḍ̇', 'ḍ̇'],
  ['क़', 'क़', 'क़', 'क़', 'क़'],
  ['̈́', '̈́', '̈́', '̈́', '̈́'],
  ['Ω', 'Ω', 'Ω', 'Ω', 'Ω'],
  ['ẛ̣', 'ẛ̣', 'ẛ̣', 'ṩ', 'ṩ'],
  // Hangul syllables and jamo.
  ['한글', '한글', '한글', '한글', '한글'],
  ['가', '가', '가', '가', '가'],
  ['각', '각', '각', '각', '각'],
  // Compatibility characters change only in NFKC and NFKD.
  ['ﬁ', 'ﬁ', 'ﬁ', 'fi', 'fi'],
  ['①', '①', '①', '1', '1'],
  ['Ａ', 'Ａ', 'Ａ', 'A', 'A'],
  ['½', '½', '½', '1⁄2', '1⁄2'],
  [' ', ' ', ' ', ' ', ' '],
  ['Ⅷ', 'Ⅷ', 'Ⅷ', 'VIII', 'VIII'],
  ['㎒', '㎒', '㎒', 'MHz', 'MHz'],
  ['Ǆ', 'Ǆ', 'Ǆ', 'DŽ', 'DŽ'],
  // Astral characters.
  ['𝅗𝅥', '𝅗𝅥', '𝅗𝅥', '𝅗𝅥', '𝅗𝅥'],
  ['𝐀', '𝐀', '𝐀', 'A', 'A'],
  ['北', '北', '北', '北', '北'],
  ['豈', '豈', '豈', '豈', '豈'],
  ['😀', '😀', '😀', '😀', '😀'],
  // Unpaired surrogates are their own starters and pass through.
  ['\ud800', '\ud800', '\ud800', '\ud800', '\ud800'],
  ['\udc00́', '\udc00́', '\udc00́', '\udc00́', '\udc00́'],
  ['á\ud800é', 'á\ud800é', 'á\ud800é', 'á\ud800é', 'á\ud800é'],
  ['\ud800á\udfff', '\ud800á\udfff', '\ud800á\udfff', '\ud800á\udfff', '\ud800á\udfff'],
  ['\ud834𝅗𝅥\udd5e', '\ud834𝅗𝅥\udd5e', '\ud834𝅗𝅥\udd5e', '\ud834𝅗𝅥\udd5e', '\ud834𝅗𝅥\udd5e'],
  // Text that does not change, or needs no engine.
  ['', '', '', '', ''],
  ['plain ASCII', 'plain ASCII', 'plain ASCII', 'plain ASCII', 'plain ASCII'],
  ['éèê', 'éèê', 'éèê', 'éèê', 'éèê'],
  ['中文 日本語', '中文 日本語', '中文 日本語', '中文 日本語', '中文 日本語'],
];
var forms = ['NFC', 'NFD', 'NFKC', 'NFKD'];
for (var t = 0; t < table.length; t++) {
  var row = table[t];
  for (var f = 0; f < 4; f++) {
    same(row[0].normalize(forms[f]), row[f + 1], 'row ' + t + ' ' + forms[f]);
    // Normalization is idempotent, and every form of a normalized string is
    // itself normalized.
    same(row[f + 1].normalize(forms[f]), row[f + 1], 'row ' + t + ' idempotent ' + forms[f]);
  }
  same(row[0].normalize(), row[1], 'row ' + t + ' default form');
  same(row[0].normalize(undefined), row[1], 'row ' + t + ' undefined form');
}

// The pinned Test262 cases.
var s = 'ẛ̣';
same('Å⫝̸क़Ω̈́'.normalize('NFC'), '\xC5⫝̸क़Ω̈́', 'test262 NFC');
same('Å⫝̸क़Ω̈́'.normalize('NFKD'), 'Å⫝̸क़Ω̈́', 'test262 NFKD');

// U+FDFA expands to eighteen characters.
check('ﷺ'.normalize('NFKC').length === 18 && 'ﷺ'.normalize('NFKD').length === 18, 'U+FDFA');
check('ﷺ'.normalize('NFC') === 'ﷺ', 'U+FDFA is canonical');

// Long text: the prefix that needs no normalization is kept as is.
var long = 'x'.repeat(100000);
same((long + 'é').normalize('NFC'), long + 'é', 'long ASCII prefix');
same((long + 'é').normalize('NFD'), long + 'é', 'long ASCII prefix NFD');
same(('é' + long).normalize('NFC'), 'é' + long, 'long ASCII suffix');
same(('é'.repeat(5000)).normalize('NFC'), 'é'.repeat(5000), 'many sequences');
same(('é'.repeat(5000)).normalize('NFD'), 'é'.repeat(5000), 'many composed');
var wide = '𝐀'.repeat(3000);
same(wide.normalize('NFKC'), 'A'.repeat(3000), 'many astral');
same(wide.normalize('NFC'), wide, 'astral unchanged');
// Many combining marks sort stably by combining class.
var marks = '';
for (var m = 0; m < 40; m++) marks += '̣́';
var sorted = 'a' + '̣'.repeat(40) + '́'.repeat(40);
same(('a' + marks).normalize('NFD'), sorted, 'combining mark order');
same(('a' + marks).normalize('NFC'), 'ạ' + '̣'.repeat(39) + '́'.repeat(40), 'combining marks compose once');

// Arguments: the receiver is converted first, then the form.
same(String.prototype.normalize.call(12), '12', 'number receiver');
same(String.prototype.normalize.call({ toString: function () { return 'é'; } }), 'é', 'object receiver');
throwsAs(TypeError, function () { String.prototype.normalize.call(null); }, 'null receiver');
throwsAs(TypeError, function () { String.prototype.normalize.call(undefined, 'NFC'); }, 'undefined receiver');
throwsAs(TypeError, function () { String.prototype.normalize.call(Symbol()); }, 'symbol receiver');
throwsAs(RangeError, function () { 'abc'.normalize('nfc'); }, 'lowercase form');
throwsAs(RangeError, function () { 'abc'.normalize('NFC1'); }, 'bad form');
throwsAs(RangeError, function () { 'é'.normalize(null); }, 'null form');
throwsAs(RangeError, function () { 'abc'.normalize(''); }, 'empty form');
throwsAs(TypeError, function () { 'abc'.normalize(Symbol()); }, 'symbol form');
var order = [];
throwsAs(RangeError, function () {
  String.prototype.normalize.call({ toString: function () { order.push('this'); return 'abc'; } },
    { toString: function () { order.push('form'); return 'x'; } });
}, 'form after receiver');
same(order.join(), 'this,form', 'conversion order');
var calls = 0;
same('abc'.normalize({ toString: function () { calls++; return 'NFKD'; } }), 'abc', 'object form');
check(calls === 1, 'form converted once');
same('é'.normalize(new String('NFD')), 'é', 'String object form');
check(String.prototype.normalize.length === 0, 'length');
check(String.prototype.normalize.name === 'normalize', 'name');
var descriptor = Object.getOwnPropertyDescriptor(String.prototype, 'normalize');
check(descriptor.writable && !descriptor.enumerable && descriptor.configurable, 'descriptor');
throwsAs(TypeError, function () { new String.prototype.normalize(); }, 'not a constructor');
check(!Object.prototype.hasOwnProperty.call(String.prototype.normalize, 'prototype'), 'no prototype');

// localeCompare treats canonically equivalent strings as identical.
var equivalent = [
  ['ö', 'ö'], ['ạ̈', 'ạ̈'], ['ạ̈', 'ạ̈'],
  ['퓛', '퓛'], ['Å', 'Å'], ['Å', 'Å'], ['Ω', 'Ω'],
  ['x̛̣', 'x̛̣'], ['ự', 'ự'], ['𝅗𝅥', '𝅗𝅥'],
  ['가', '가'], ['ḍ̇', 'ḍ̇'], ['café', 'café'],
  ['long prefix, long prefix é', 'long prefix, long prefix é'],
];
for (var e = 0; e < equivalent.length; e++) {
  check(equivalent[e][0].localeCompare(equivalent[e][1]) === 0, 'equivalent ' + e);
  check(equivalent[e][1].localeCompare(equivalent[e][0]) === 0, 'equivalent reversed ' + e);
}
// Distinct strings are ordered consistently, with base letters first.
check('a'.localeCompare('b') === -1 && 'b'.localeCompare('a') === 1 && 'a'.localeCompare('a') === 0, 'ASCII');
check('a'.localeCompare('ab') === -1 && 'ab'.localeCompare('a') === 1, 'prefix');
check('a'.localeCompare('á') === -1 && 'á'.localeCompare('a') === 1, 'accent after base');
check('é'.localeCompare('f') === -1 && 'f'.localeCompare('é') === 1, 'accented letters sort with their base');
check('é'.localeCompare('e') === 1, 'accented after unaccented');
check('résumé'.localeCompare('resume') !== 0, 'accents differ');
check('\ud800'.localeCompare('\ud800') === 0 && '\ud800'.localeCompare('a') === 1, 'lone surrogate');
check('aé'.localeCompare('aè') === 'aé'.normalize('NFD').localeCompare('aè'.normalize('NFD')), 'NFD invariance');
// Intl's collator (docs/intl.md) orders case after the base letter; the
// equivalent pair keeps its order in a stable sort.
same(['z', '\u00e9', 'e', 'a', 'f', 'e\u0301', 'E'].sort(function (x, y) { return x.localeCompare(y); }).join(), ['a', 'e', 'E', '\u00e9', 'e\u0301', 'f', 'z'].join(), 'sorting');
check('b'.localeCompare() === -1 && 'undefined'.localeCompare() === 0, 'missing argument is "undefined"');
check('1'.localeCompare(1) === 0, 'argument converted');
check(String.prototype.localeCompare.length === 1, 'localeCompare length');
throwsAs(TypeError, function () { String.prototype.localeCompare.call(null, 'a'); }, 'localeCompare null receiver');
throwsAs(TypeError, function () { 'a'.localeCompare(Symbol()); }, 'localeCompare symbol');
