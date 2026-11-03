// A pattern's alternatives form a chain in the RegExp engine's IR. Computing
// the pattern's possible first code units recursed once per alternative and
// overflowed the engine's stack at about 2,000 (a YouTube script hit this).
function alternatives(count, make) {
  const parts = [];
  for (let i = 0; i < count; i++) parts.push(make(i));
  return parts.join('|');
}

// No shared prefix: the start is a set of first units.
const mixed = new RegExp('^(?:' + alternatives(5000, (i) => String.fromCharCode(97 + (i % 26)) + i + '\\d+x') + ')$');
const last = String.fromCharCode(97 + (4999 % 26)) + 4999 + '1x';
console.log(mixed.test(last), mixed.test('a042x'), mixed.test('b4999' + '1x'), mixed.test('nope'));

// A shared literal prefix.
const prefixed = new RegExp('key_(?:' + alternatives(5000, (i) => 'v' + i + '\\b') + ')', 'g');
console.log(JSON.stringify('x key_v4321 y key_v12 z key_w1'.match(prefixed)));

// An empty alternative makes the pattern nullable: every position is tried.
const nullable = new RegExp(alternatives(3000, (i) => 'n' + i + '[a-z]') + '|', 'g');
console.log('n7q n2999z'.replace(nullable, '#'));

// Case-insensitive, with a lookahead on each alternative.
const icase = new RegExp('(?:' + alternatives(3000, (i) => 'Word' + i + '(?=!)') + ')', 'i');
console.log(icase.exec('say WORD2500!')[0], icase.test('word2500?'));
