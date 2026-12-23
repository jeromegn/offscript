// Tens of thousands of alternatives (docs/regexp-engine.md): the parser
// builds a long alternation as a balanced tree of short chains, so the
// engine's recursive IR passes and the tree's drop stay shallow. Without it,
// about 50,000 loop-free alternatives exhausted the call stack. Nested
// groups that each hold a long alternation can still build a deep tree; past
// a bound that is a SyntaxError, never a trap. The first block's output
// matches Node.
function alternation(n, make) {
  var parts = [];
  for (var i = 0; i < n; i++) parts.push(make(i));
  return parts.join('|');
}
for (var n of [3000, 20000, 50000, 200000]) {
  var results = [];
  var re = new RegExp(alternation(n, i => 'k' + i + '[xy]'));
  results.push(re.test('zz k' + (n - 1) + 'y'), re.exec('k' + (n >> 1) + 'x')[0], re.test('k' + n + 'z'));
  var g = new RegExp(alternation(n, i => '(?:a' + i + ')'), 'g');
  results.push(('a' + (n - 1) + ' a7 a' + n).match(g).length);
  var icase = new RegExp(alternation(Math.min(n, 5000), i => 'Q' + i + '(?=!)'), 'i');
  results.push(icase.exec('q' + (Math.min(n, 5000) - 2) + '!').index);
  var nullable = new RegExp('(?:' + alternation(n, i => 'n' + i) + ')?$');
  results.push(nullable.exec('xn' + (n - 1)).index);
  console.log(n, JSON.stringify(results));
}
var grouped = new RegExp('(?:' + alternation(50000, i => 'g' + i) + ')+$');
console.log(grouped.test('g1g49999'), grouped.test('g1g50000'));

// Nested groups ending in long alternations: matched or refused with a
// SyntaxError (Node matches them all).
function nested(levels, width, capture) {
  var s = 'z';
  for (var i = 0; i < levels; i++) {
    var alts = [];
    for (var j = 0; j < width - 1; j++) alts.push('w' + j);
    alts.push(capture ? '(' + s + ')*' : s);
    s = '(?:' + alts.join('|') + ')';
  }
  return s;
}
for (var [levels, width, capture] of [[120, 2, true], [127, 1, true], [255, 1, false], [20, 64, false],
                                       [40, 64, true], [127, 3000, true], [255, 64, false]]) {
  var out;
  try { out = new RegExp(nested(levels, width, capture)).exec('z')[0]; } catch (e) { out = e.constructor.name; }
  console.log(levels, width, out === 'z' || out === 'SyntaxError');
}

// The source alone exceeds the program cache's 2 MiB budget in UTF-16.
// A repeat can reuse the compiled program. Changing the flags displaces
// it, and the earlier objects must still recompile with the original flags.
var source = '^([' + 'x'.repeat(1 << 20) + '])a$';
var exact = new RegExp(source);
if (exact.exec('xa')[1] !== 'x') throw new Error('large capture');
var again = new RegExp(source);
if (again.test('xA')) throw new Error('large cache hit');
var folded = new RegExp(source, 'i');
if (!folded.test('xA') || exact.test('xA') || !again.test('xa') || !folded.test('xA')) {
  throw new Error('large pattern eviction lost flags');
}
