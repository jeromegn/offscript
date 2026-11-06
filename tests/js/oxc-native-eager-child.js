// This ordinary child remains native because BigInt literals do not interpret.
// Native statistics must count its eager oxc body, even before make promotes.
function make(n) {
  return function add(value) {
    var exact = 0n;
    if (exact !== 0n) throw new Error('BigInt changed');
    return n + value;
  };
}
var a = make(10), b = make(20), c = make(30);
print(a(1)); print(b(2)); print(c(3)); print(a(4));

// A dynamic eval unit can retain the same eager leaf in its own class of scopes.
var canEval = false;
try { canEval = (0, eval)('1') === 1; } catch (_) {}
if (canEval) {
  var child = (0, eval)('(function outer(n) { return function recur(i) { return i ? recur(i - 1) + n : 0; }; })(3)');
  if (child(4) !== 12 || child.name !== 'recur') throw Error('eval child');
  var other = (0, eval)('(function outer(n) { return function recur(i) { return i ? recur(i - 1) + n : 0; }; })(5)');
  if (other(2) !== 10 || child(2) !== 6) throw Error('eval child scope');
}
