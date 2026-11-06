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
if (canEval) {
  var factory = (0, eval)('(function factory(value) { return (input) => [0n, this, arguments[0], new.target, input]; })');
  var receiver = {};
  var arrow = factory.call(receiver, 7), result = arrow(8);
  if (result[0] !== 0n || result[1] !== receiver || result[2] !== 7 || result[3] !== undefined || result[4] !== 8) throw Error('eval arrow context');
  var constructArrow = new factory(9), constructed = constructArrow(10);
  if (constructed[2] !== 9 || constructed[3] !== factory || constructed[4] !== 10) throw Error('eval arrow new.target');
}
if (canEval) {
  var lexicalArguments = (0, eval)('(function outer() { return function shadow() { var exact = 0n; let arguments = 5; return arguments; }; })()');
  if (lexicalArguments() !== 5) throw Error('leaf lexical arguments');
  var parameterArguments = (0, eval)('(function outer() { return function shadow(arguments) { var exact = 0n; return arguments; }; })()');
  if (parameterArguments(7) !== 7) throw Error('leaf parameter arguments');
  var defaultArguments = (0, eval)('(function outer() { return function shadow(value = arguments[1]) { var exact = 0n; let arguments = 5; return [value, arguments]; }; })()');
  var pair = defaultArguments(undefined, 8);
  if (pair[0] !== 8 || pair[1] !== 5) throw Error('leaf parameter/body arguments');
}
