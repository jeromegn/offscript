// The RegExp engine keeps two subjects (docs/regexp-engine.md): a tokenizer's
// sticky or lastIndex loop over one long source with matches against short
// strings in between copies the source once. Matches must not mix subjects
// up: same-length strings, literals and built strings, three subjects in
// rotation, and the empty literal.
function same(actual, expected, what) {
  if (actual !== expected) throw new Error(what + ": " + actual + " !== " + expected);
}
var parts = [];
for (var i = 0; i < 300; i++) parts.push(i % 7 === 0 ? "#a1f" : "w" + i);
var source = parts.join(" ");
var literal = "alpha beta #fff gamma delta #abc epsilon zeta";
var WORD_END = /[ ]|$/g, HEX = /[\da-f]/i, STICKY = /\w+/y;
function tokens(text) {
  var out = [], pos = 0, hex = 0;
  while (pos < text.length) {
    WORD_END.lastIndex = pos + 1;
    WORD_END.test(text);
    var end = WORD_END.lastIndex === 0 ? text.length : WORD_END.lastIndex - 1;
    var word = text.slice(pos, end);
    // Short subjects in between, as postcss does with css.charAt(next).
    if (word.charAt(0) === "#" && HEX.test(word.charAt(1))) hex++;
    STICKY.lastIndex = 0;
    if (STICKY.test(word.charAt(0))) out.push(word.length);
    pos = end + 1;
  }
  return out.length + ":" + hex + ":" + out.slice(0, 5).join(",");
}
same(tokens(source), "257:43:2,2,2,2,2", "built source");
same(tokens(literal), "6:2:5,4,5,5,7", "literal source");
same(tokens(source.toUpperCase()), "257:43:2,2,2,2,2", "another built source");
var hexWords = source.split(" ").filter(function (w) { return /#[\da-f]+$/.test(w); }).length;
same(hexWords, 43, "split and filter");
// Same-length subjects are told apart by identity, not length.
var a = "x".repeat(50) + "1", b = "x".repeat(50) + "2", c = "y".repeat(51);
var digit = /\d/g, results = [];
for (var round = 0; round < 3; round++) {
  [a, b, c, a].forEach(function (s) { digit.lastIndex = 0; var m = digit.exec(s); results.push(m ? m[0] + m.index : "-"); });
}
same(results.join(""), "150250-150".repeat(3), "same-length subjects");
// Global replace with a callback that matches other strings.
var replaced = source.slice(0, 60).replace(/w(\d+)/g, function (all, n) { return /[05]$/.test(n) ? "W" : all; });
same(replaced, "#a1f w1 w2 w3 w4 W w6 #a1f w8 w9 W w11 w12 w13 #a1f W w", "nested matches");
same(/^$/.test(""), true, "empty literal");
same(/x/.test(""), false, "empty literal without a match");
same("".split(/,/).length, 1, "empty split");
same(/(\d)\1/.exec("1223")[0] + /a/.exec(literal).index, "220", "literal after built");
// A slice of a subject is matched in its buffer: the slice's own bounds
// apply to anchors, word boundaries and lookbehind.
var base = "xx" + "ab cd ef";
same(/\w+/.exec(base)[0], "xxab", "base subject");
same(/^ab\b/.test(base.slice(2)), true, "anchor at a slice start");
same(/(?<=x)ab/.test(base.slice(2)), false, "lookbehind stops at a slice start");
same(/(?<=x)ab/.test(base), true, "lookbehind in the whole string");
same(/b$/.test(base.slice(0, 4)), true, "end anchor at a slice end");
same(/a\b/.test(base.slice(2, 3)), true, "word boundary at a slice end");
same(/cd/.exec(base.substring(3)).index, 2, "index relative to the slice");
same(/cd/.exec(base.slice(3).slice(1)).index, 1, "slice of a slice");
var staticBase = "lit: one two three";
same(/one/.exec(staticBase).index, 5, "literal subject");
same(/^two/.test(staticBase.slice(9)), true, "literal slice");
same(/(?<=:) one/.test(staticBase.slice(4)), false, "lookbehind at a literal slice start");
// A lexer that consumes its input with slice(), as marked does.
var src = parts.join("\n"), count = 0, rules = [/^#[\da-f]+/i, /^w\d+/, /^\n+/];
while (src) {
  var matched = false;
  for (var r = 0; r < rules.length; r++) {
    var cap = rules[r].exec(src);
    if (cap) { src = src.slice(cap[0].length); count++; matched = true; break; }
  }
  if (!matched) throw new Error("lexer stuck at " + JSON.stringify(src.slice(0, 10)));
}
same(count, 599, "slicing lexer");
// A pattern anchored at the start (`^` without `m` heading every
// alternative) is tried at its start position only.
same(/^b/.test("ab"), false, "anchored, later position");
same(/^a|b/.exec("cb")[0], "b", "one alternative anchored");
same(/(?:^a|^b)c/.exec("xbc"), null, "every alternative anchored");
same(/(^b)/.exec("bb").index, 0, "anchor in a group");
same(/^b/m.exec("a\nb").index, 2, "multiline is not anchored");
var anchoredGlobal = /^w/g;
anchoredGlobal.lastIndex = 1;
same(anchoredGlobal.test("ww"), false, "anchored with lastIndex past the start");
same(anchoredGlobal.lastIndex, 0, "lastIndex reset");
same("w1w2".replace(/^w/g, "x"), "x1w2", "anchored global replace");
same("a,b".split(/^,/).length, 1, "anchored split");
same(/(?=b)^|b/.exec("ab").index, 1, "lookahead before the anchor");
