var indirect = globalThis.eval;
var evalValue = 4;
let evalLexical = 9;
var evalObject = { value: 3, add: function (x) { return this.value + x; } };
function check(value, expected) {
  if (value !== expected) throw new Error(String(value) + ' != ' + String(expected));
}
if (typeof indirect === 'function') {
check(indirect('evalValue + evalLexical'), 13);
check(indirect('evalObject.add(5)'), 8);
check(indirect('this === globalThis'), true);
check(indirect('evalValue += 2'), 6);
check(indirect('evalValue += 2'), 8);
check(indirect('false ? missingValue : evalValue'), 8);
check(indirect('null ?? evalValue'), 8);
check(indirect('evalObject?.value'), 3);
check(indirect('typeof noSuchEvalName'), 'undefined');
check(indirect('delete evalObject.value'), true);
evalObject.value = 10;
check(indirect('evalObject.value'), 10);
evalObject.value = 11;
check(indirect('evalObject.value'), 11);
var objectSource = '({ "a": [1, "two", null, true], b: { c: 3 } })';
var firstObject = indirect(objectSource), secondObject = indirect(objectSource);
check(firstObject === secondObject, false);
firstObject.a[0] = 99;
check(secondObject.a[0], 1);
check(JSON.stringify(secondObject), '{"a":[1,"two",null,true],"b":{"c":3}}');
// A value-only string is not made a new canonical property key, including
// when an existing map keeps the spelling under a map-local interned key.
var mapLocalKey = 'value-only-eval-key-' + 'x'.repeat(80);
var mapLocalObject = {};
mapLocalObject[mapLocalKey] = 21;
var evaluatedKey = indirect('true ? ' + JSON.stringify(mapLocalKey) + ' : ""');
check(mapLocalObject[evaluatedKey], 21);
mapLocalObject[evaluatedKey] = 22;
check(mapLocalObject[mapLocalKey], 22);
check(Object.keys(mapLocalObject).join(), mapLocalKey);
function nestedEval() { return indirect('evalValue * 2'); }
check(indirect('nestedEval() + evalValue'), 24);
check(indirect('nestedEval() + evalValue'), 24);
function throwingEval() { throw 'eval exception'; }
try { indirect('throwingEval()'); throw new Error('missing throw'); }
catch (error) { check(error, 'eval exception'); }
check(indirect('evalValue + 1'), 9);
(function () {
  'use strict';
  check(indirect('evalSloppyCreated = 17'), 17);
  check(indirect('this === globalThis'), true);
  try { indirect('throwingEval()'); } catch (error) { check(error, 'eval exception'); }
  try { strictAfterEvalThrow = 1; throw new Error('strictness lost'); }
  catch (error) { check(error.name, 'ReferenceError'); }
})();
check(delete globalThis.evalSloppyCreated, true);
// Declarations, strict code, multiple statements and closures retain the
// general dynamic path until their data-only entry protocol is implemented.
check(indirect('var evalDeclared = 5; function evalDeclaredFn(x) { return x + evalDeclared; } evalDeclaredFn(2)'), 7);
check(indirect('let evalLocalOnly = 2; evalLocalOnly + evalLexical'), 11);
check(typeof evalLocalOnly, 'undefined');
check(indirect('"use strict"; var evalStrictOnly = 3; evalStrictOnly'), 3);
check(typeof evalStrictOnly, 'undefined');
check(indirect('1; try { 2 } finally { 3 }'), 2);
check(Object.getOwnPropertyDescriptor(globalThis, 'evalDeclared').configurable, true);
check(delete globalThis.evalDeclared, true);
// Raw direct-eval syntax is unsupported by whole-module artifacts. Keeping
// this function's source in text lets that gate compile the fixture too.
var directCaller = new Function('a', 'var b = 3; check(eval("arguments[0] + b"), a + b); eval("var addedByEval = a * b"); return addedByEval;');
check(directCaller(2), 6);
check(directCaller(3), 9);
var constructed = new Function('a', 'return a + 2');
check(constructed(3), 5);
check(constructed.toString(), 'function anonymous(a\n) {\nreturn a + 2\n}');
for (var badSource of ['({a: 1,', '({__proto__: null, __proto__: null})', 'new.target', 'super.x']) {
  try { indirect(badSource); throw new Error('accepted ' + badSource); }
  catch (error) { check(error.name, 'SyntaxError'); }
}
}
print('tier0 eval expressions ok');
