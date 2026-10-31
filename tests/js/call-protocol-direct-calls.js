function check(a, e, l) { if (a !== e) throw new Error(l + ': ' + a + ' !== ' + e); }
function add(a, b) { return a + b; }
function sloppyThis() { return this; }
function strictFn() { 'use strict'; return this; }
var g = this;
function run() {
  var s = 0;
  for (var i = 0; i < 5; i++) s = add(s, i);
  check(s, 10, 'direct call result');
  check(sloppyThis(), g, 'sloppy receiver through direct call');
  check(strictFn(), undefined, 'strict receiver');
  function inner(x) { return x * 2; }
  check(inner(21), 42, 'nested declaration');
  var saved = add;
  add = function (a, b) { return 'replaced'; };
  check(add(1, 2), 'replaced', 'reassigned global function');
  add = saved;
  check(add(1, 2), 3, 'restored');
  globalThis.add = function () { return 'via globalThis'; };
  check(add(1, 2), 'via globalThis', 'rebound through the global object');
  add = saved;
  inner = function () { return 'inner replaced'; };
  check(inner(1), 'inner replaced', 'reassigned nested declaration');
  try { notAFunction(); throw 0; } catch (e) { check(e instanceof ReferenceError, true, 'missing name'); }
  var fib = function f(n) { return n < 2 ? n : f(n - 1) + f(n - 2); };
  check(fib(15), 610, 'named function expression recursion');
  return 'ok';
}
function notCallableLater() {}
check(run(), 'ok', 'run');
var depth = 0; function deep() { depth++; deep(); }
try { deep(); } catch (e) { check(e instanceof RangeError, true, 'depth through direct calls'); }
print('direct ok ' + depth);
