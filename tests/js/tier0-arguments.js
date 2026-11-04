function argsCheck(value, expected) { if (value !== expected) throw value; }
function mappedTier0(a, b) {
  var alias = arguments;
  arguments[0] = 8;
  argsCheck(a, 8);
  a = 12;
  argsCheck(alias[0], 12);
  mutateTier0Args(alias);
  argsCheck(b, 19);
  delete alias[0];
  a = 24;
  argsCheck(alias[0], undefined);
  return alias;
}
function mutateTier0Args(args) { try { args[1] = 19; } catch (error) { throw error; } }
function strictTier0Args(a) {
  'use strict';
  var args = arguments;
  args[0] = 5;
  argsCheck(a, 2);
  a = 8;
  argsCheck(args[0], 5);
  return args;
}
function retainTier0Args(a) { return arguments; }
for (var x = 0; x < 5; x++) {
  var mapped = mappedTier0(1, 2);
  argsCheck(mapped[1], 19);
  argsCheck(mapped.length, 2);
  argsCheck(mapped.callee, mappedTier0);
  var strictArgs = strictTier0Args(2);
  argsCheck(strictArgs[0], 5);
  argsCheck(retainTier0Args(7)[0], 7);
}
var escaped = retainTier0Args(9);
escaped[0] = 10;
argsCheck(escaped[0], 10);
print('tier0 arguments ok');
