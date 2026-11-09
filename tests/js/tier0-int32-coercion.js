function checkInt32(actual, expected) {
  if (actual !== expected || (expected === 0 && 1 / actual !== Infinity)) {
    throw new Error('int32: ' + String(actual) + ' != ' + String(expected));
  }
}
function ordinaryInt32(value) { return value | (0); }
var int32Casts = [ordinaryInt32];
// Whole-module regressions do not provide the dynamic compiler.
if (typeof globalThis.eval === 'function') {
  int32Casts.push(new Function('value', 'return value | (0);'));
  int32Casts.push((0, eval)('(function(value) { return value | 0.0; })'));
}
var int32Inputs = [0, -0, NaN, Infinity, -Infinity, 1.75, -1.75,
  2147483648, 4294967295, 4294967296, -4294967297, 9007199254740991,
  undefined, null, true, false, '4294967295', '', 'not numeric'];
var int32Expected = [0, 0, 0, 0, 0, 1, -1,
  -2147483648, -1, 0, -1, -1, 0, 0, 1, 0, -1, 0, 0];
for (var int32Cast of int32Casts) {
  for (var n = 0; n < int32Inputs.length; n++) {
    checkInt32(int32Cast(int32Inputs[n]), int32Expected[n]);
  }
  var log = '';
  checkInt32(int32Cast({ valueOf: function() { log += 'v'; return {}; },
    toString: function() { log += 's'; return '4294967295'; } }), -1);
  if (log !== 'vs') throw new Error('coercion order: ' + log);
  checkInt32(int32Cast({ [Symbol.toPrimitive]: function(hint) {
    if (hint !== 'number') throw new Error('coercion hint');
    return -3.5;
  } }), -3);
  for (var invalid of [1n, Object(1n), Symbol('int32'), {
    valueOf: function() { throw 'int32 sentinel'; }
  }]) {
    var threw = false;
    try { int32Cast(invalid); }
    catch (error) {
      threw = true;
      if (error !== 'int32 sentinel' && !(error instanceof TypeError)) throw error;
    }
    if (!threw) throw new Error('missing coercion exception');
    checkInt32(int32Cast(3.5), 3);
  }
}
// A nonliteral RHS must run before coercion, even if it returns zero.
var rhsState = 1, rhsLog = '';
var rhsValue = { valueOf: function() { rhsLog += 'v'; return rhsState; } };
checkInt32(rhsValue | (rhsLog += 'r', rhsState = 7, 0), 7);
if (rhsLog !== 'rv') throw new Error('RHS/coercion order');
if (typeof globalThis.eval === 'function') {
  var int32Rhs = new Function('value', 'rhs', 'return value | rhs();');
  rhsState = 2; rhsLog = '';
  checkInt32(int32Rhs(rhsValue, function() { rhsLog += 'r'; rhsState = 9; return 0; }), 9);
  if (rhsLog !== 'rv') throw new Error('dynamic RHS/coercion order');
  var source = 'function int32Source(value) { return value | (0); }';
  if ((0, eval)('(' + source + ')').toString() !== source) throw new Error('int32 source');
  var Int32Generator = (function*() {}).constructor;
  var int32Generator = Int32Generator('return (yield 1) | 0;')();
  checkInt32(int32Generator.next().value, 1);
  checkInt32(int32Generator.next(4294967295).value, -1);
  var Int32Async = (async function() {}).constructor;
  Int32Async('value', 'return (await value) | 0;')(Promise.resolve(-3.75))
    .then(function(value) { checkInt32(value, -3); });
  var Int32AsyncGenerator = (async function*() {}).constructor;
  var int32AsyncGenerator = Int32AsyncGenerator('return (yield 2) | 0;')();
  int32AsyncGenerator.next().then(function(first) {
    checkInt32(first.value, 2);
    return int32AsyncGenerator.next(4294967295);
  }).then(function(last) {
    if (!last.done) throw new Error('int32 async generator completion');
    checkInt32(last.value, -1);
  });
}
print('tier0 int32 coercion ok');
