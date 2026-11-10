// Many distinct eval and Function sources: each one compiles its own dynamic
// unit (past the 128-entry expression cache), so later units reuse the
// compiler's per-runtime memos (frozen arities, code-reference holders,
// printed runtime types and pools). Every unit must keep exact eval semantics.
// Whole-module runs have no dynamic compiler: keep direct eval syntax inside
// source text, and check only where eval exists. Expected values are node's.
var indirect = globalThis.eval;
var distinctLog = [];
if (typeof indirect === 'function') {
  indirect(`
function distinctCheck(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + String(actual) + ' !== ' + String(expected));
}
// Fill the expression cache, then go past it with distinct expressions.
var total = 0;
for (var i = 0; i < 300; i++) total += (0, eval)('(' + i + ' * 2 + 1)');
distinctCheck(total, 90000, 'distinct indirect expressions');

// Indirect eval: global scope, configurable var and function bindings,
// private lexical declarations, completion values.
for (var round = 0; round < 3; round++) {
  var name = 'distinctGlobal' + round;
  distinctCheck((0, eval)('var ' + name + ' = ' + round + '; function ' + name + 'Fn() { return ' + name + ' + 1; } ' + name + 'Fn()'), round + 1, 'indirect completion');
  distinctCheck(globalThis[name], round, 'indirect var on global');
  distinctCheck(Object.getOwnPropertyDescriptor(globalThis, name).configurable, true, 'indirect var configurable');
  distinctCheck(delete globalThis[name], true, 'indirect var deletable');
  distinctCheck(typeof globalThis[name], 'undefined', 'indirect var deleted');
  distinctCheck(delete globalThis[name + 'Fn'], true, 'indirect function deletable');
  distinctCheck((0, eval)('let lexical' + round + ' = 3; lexical' + round + ' * 2'), 6, 'indirect lexical');
  distinctCheck(typeof globalThis['lexical' + round], 'undefined', 'indirect lexical private');
  distinctCheck((0, eval)('"use strict"; var strictOnly' + round + ' = 1; typeof strictOnly' + round), 'number', 'strict indirect var');
  distinctCheck(typeof globalThis['strictOnly' + round], 'undefined', 'strict indirect var private');
  distinctCheck((0, eval)('this') === globalThis, true, 'indirect this');
}
var shadowLocal = 'global';
function indirectSeesGlobal() { var shadowLocal = 'local'; return [(0, eval)('shadowLocal'), eval('shadowLocal')]; }
var seen = indirectSeesGlobal();
distinctCheck(seen[0] + ',' + seen[1], 'global,local', 'indirect vs direct scope');

// Direct eval: the caller's variable environment, arguments, this, new.target.
function directCaller(p, salt) {
  var local = 4;
  distinctCheck(eval('p + local + ' + salt), p + 4 + salt, 'direct caller scope');
  eval('var added' + salt + ' = 7; function readAdded() { return added' + salt + ' + p; }');
  distinctCheck(eval('added' + salt), 7, 'direct hoisted var');
  distinctCheck(readAdded(), 7 + p, 'direct hoisted function');
  distinctCheck(eval('delete added' + salt), true, 'direct var deletable');
  distinctCheck(eval('typeof added' + salt), 'undefined', 'direct var deleted');
  distinctCheck(eval('arguments[0] + ' + salt), p + salt, 'direct arguments');
  eval('arguments[0] = ' + (salt + 100));
  distinctCheck(p, salt + 100, 'direct mapped arguments');
  distinctCheck(eval('this; ' + salt) , salt, 'direct completion');
  distinctCheck(eval('this'), this, 'direct this');
  distinctCheck(eval('new.target'), new.target, 'direct new.target');
  distinctCheck(eval('let hidden = ' + salt + '; hidden'), salt, 'direct lexical');
  distinctCheck(typeof hidden, 'undefined', 'direct lexical private');
  return eval('(function () { return local + p + ' + salt + '; })');
}
for (var d = 0; d < 40; d++) {
  var escaped = directCaller(2, d);
  for (var k = 0; k < 5; k++) distinctCheck(escaped(), 4 + d + 100 + d, 'escaped eval closure');
}
var constructed = new directCaller(1, 1000);
distinctCheck(typeof constructed, 'function', 'direct eval in constructor returns its closure');
distinctCheck(constructed(), 4 + 1100 + 1000, 'constructor eval closure');
function directStrict(p, salt) {
  'use strict';
  eval('var strictAdded' + salt + ' = 1');
  distinctCheck(eval('typeof strictAdded' + salt), 'undefined', 'inherited strict var');
  eval('arguments[0] = 9');
  distinctCheck(p, 5, 'strict unmapped arguments');
  return eval('this');
}
for (var s = 0; s < 5; s++) distinctCheck(directStrict(5, s), undefined, 'strict this');

// Eval inside eval, parameter defaults, class field initializers.
for (var n = 0; n < 5; n++) {
  distinctCheck(eval('var outerN = ' + n + '; eval("outerN + ' + n + '")'), 2 * n, 'nested eval');
  var withDefault = eval('(function (a, b = eval("a * ' + (n + 2) + '")) { return b; })');
  distinctCheck(withDefault(3), 3 * (n + 2), 'eval in parameter default');
  var Fielded = eval('(class { field = eval("this.constructor.name.length + ' + n + '"); })');
  distinctCheck(new Fielded().field, n, 'eval in class field');
}

// Aliased and shadowed eval.
var alias = eval;
function aliasCaller() { var aliasLocal = 1; return alias('typeof aliasLocal'); }
distinctCheck(aliasCaller(), 'undefined', 'aliased eval is indirect');
function shadowed() { var eval = function (s) { return 'shadow:' + s; }; return eval('1 + 1'); }
distinctCheck(shadowed(), 'shadow:1 + 1', 'shadowed eval');

// Early errors are SyntaxErrors thrown when the eval runs.
for (var e = 0; e < 4; e++) {
  var thrown = null;
  try { (0, eval)('var ok' + e + ' = 1; let let = ' + e + ';'); } catch (error) { thrown = error; }
  distinctCheck(thrown instanceof SyntaxError, true, 'early error');
  distinctCheck(typeof globalThis['ok' + e], 'undefined', 'no bindings after early error');
  thrown = null;
  try { eval('(' + e); } catch (error) { thrown = error; }
  distinctCheck(thrown instanceof SyntaxError, true, 'direct early error');
}

// Functions created by eval outlive the call, and stay correct when hot.
var made = [];
for (var m = 0; m < 20; m++) made.push((0, eval)('(function (x) { var sum = 0; for (var j = 0; j < x; j++) sum += j + ' + m + '; return sum; })'));
var hot = 0;
for (var r = 0; r < 200; r++) for (var f = 0; f < made.length; f++) hot += made[f](10);
distinctCheck(hot, 200 * (20 * 45 + 10 * 190), 'hot eval functions');

// Function constructors, distinct each time.
var fnTotal = 0;
for (var c = 0; c < 150; c++) fnTotal += new Function('a', 'b', 'return a * b + ' + c)(c, 2);
distinctCheck(fnTotal, 150 * 149 + 149 * 150 / 2, 'distinct Function constructors');
distinctLog.push('ok');
`);
}
print('eval distinct units ' + (distinctLog.length === 0 || distinctLog[0] === 'ok' ? 'ok' : 'failed'));
