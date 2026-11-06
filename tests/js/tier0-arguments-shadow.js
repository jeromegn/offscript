// Exercise both ordinary source and eval-created functions without native islands.
function checkArgumentsShapes(lexical, parameter, defaults, factory) {
  var receiver = {};
  for (var i = 0; i < 5; i++) {
    try {
      if (lexical() !== 5) throw Error('value');
    } catch (e) { throw Error('lexical: ' + e); }
    try {
      if (parameter(7) !== 7) throw Error('value');
    } catch (e) { throw Error('parameter: ' + e); }
    try {
      var pair = defaults(undefined, 8);
      if (pair[0] !== 8 || pair[1] !== 5) throw Error('value');
    } catch (e) { throw Error('defaults: ' + e); }
    try {
      var arrow = factory.call(receiver, 7), result = arrow(8);
      if (result[0] !== receiver || result[1] !== 7 || result[2] !== undefined || result[3] !== 8) throw Error('call');
      var constructed = new factory(9), value = constructed(10);
      if (value[0] === receiver || value[1] !== 9 || value[2] !== factory || value[3] !== 10) throw Error('construct');
    } catch (e) { throw Error('arrow: ' + e); }
  }
}
checkArgumentsShapes(
  function() { let arguments = 5; return arguments; },
  function(arguments) { return arguments; },
  function(value = arguments[1]) { let arguments = 5; return [value, arguments]; },
  function factory(value) { return (input) => [this, arguments[0], new.target, input]; }
);
var canEval = false;
try { canEval = (0, eval)('1') === 1; } catch (_) {}
if (canEval) {
  var lexical = (0, eval)('(function outer() { return function shadow() { let arguments = 5; return arguments; }; })()');
  var parameter = (0, eval)('(function outer() { return function shadow(arguments) { return arguments; }; })()');
  var defaults = (0, eval)('(function outer() { return function shadow(value = arguments[1]) { let arguments = 5; return [value, arguments]; }; })()');
  var factory = (0, eval)('(function factory(value) { return (input) => [this, arguments[0], new.target, input]; })');
  checkArgumentsShapes(lexical, parameter, defaults, factory);
}
// Non-simple parameters alone do not make a body lexical an arguments object.
function restArguments(...rest) { let arguments = 5; return arguments + rest[0]; }
for (var i = 0; i < 5; i++) {
  if (restArguments(2) !== 7) throw Error('rest arguments');
}
