// The RegExp engine bounds its backtrack stack (32 MiB by default) and its
// heap (1 GiB): a match that would need more throws a RangeError, as V8
// does when it exhausts its backtrack stack, instead of growing the
// engine's memory until the program dies. The engine stays usable after.
// Run this under a memory cap when changing the bound
// (docs/regexp-engine.md, "Bounds").
function attempt(name, f) {
  try {
    console.log(name, 'returned', f());
  } catch (e) {
    console.log(name, 'threw', e instanceof RangeError ? 'RangeError' : String(e), e.message);
  }
}
var big = 'a'.repeat(1000000);
attempt('captured star', function () { return /^(a)*c/.test(big); });
attempt('after', function () { return /a+/.exec('xaay')[0]; });
attempt('lookahead in a loop', function () { return /^(?:(?=(a))a)*c/.test(big); });
attempt('global replace', function () { return big.replace(/(a|b)*c|x/g, '').length; });
attempt('split', function () { return big.split(/(?:(a)|b)*c/).length; });
attempt('match', function () { return big.match(/(a|b)*c|z/g); });
attempt('sticky exec', function () { var re = /(?:a|(b))*c/y; re.lastIndex = 0; return re.exec(big); });
attempt('after all', function () { return 'x-y-z'.replace(/-/g, '+') + ' ' + /(\d+)-(\d+)/.exec('10-20').slice(1).join(','); });
// The pattern that used to backtrack without end (03d7b916) and its kin.
attempt('nested empty loops', function () { return /(?:(?:a*){2}){2}x/.test('a'); });
attempt('nested empty loops, captures', function () { return /(?:(a*){0,2}){0,2}x/.exec('aaa'); });
attempt('nested empty loops, match', function () { return /(?:(?:a*){2}){2}/.exec('aaba')[0]; });
// Many failures in a row leave the engine's memory reused, not grown.
var thrown = 0;
for (var i = 0; i < 20; i++) {
  try { /^(a)*c/.test(big); } catch (e) { if (e instanceof RangeError) thrown++; }
}
console.log('repeated', thrown, /b+/.exec('abbc')[0]);
// A modest input is far from the bound.
console.log('modest', /^(a)*c/.test(big.slice(0, 20000)), /^(?:a|b)*$/.test(big.slice(0, 200000)));
