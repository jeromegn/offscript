var evalFunctions = globalThis.eval;
function evalFunctionCheck(value, expected, label) {
  if (value !== expected) throw new Error(label + ': ' + value + ' != ' + expected);
}
let evalFunctionConflict = 12;
if (typeof evalFunctions === 'function') {
  var declarationSource = 'var evalFunctionVar = 3; function evalFunctionAdd(x) { return x + evalFunctionVar; } let hidden = 5; function evalFunctionFactory(x) { return function evalFunctionChild(y) { hidden += y; return x + hidden; }; } evalFunctionAdd(4);';
  evalFunctionCheck(evalFunctions(declarationSource), 7, 'completion');
  evalFunctionCheck(typeof hidden, 'undefined', 'lexical isolation');
  evalFunctionCheck(Object.getOwnPropertyDescriptor(globalThis, 'evalFunctionVar').configurable, true, 'var configurable');
  evalFunctionCheck(Object.getOwnPropertyDescriptor(globalThis, 'evalFunctionAdd').configurable, true, 'function configurable');
  var evalSavedFactory = evalFunctionFactory;
  var evalSavedClosure = evalSavedFactory(10);
  for (var k = 0; k < 6; k++) evalFunctionCheck(evalFunctionAdd(k), k + 3, 'hot declaration');
  evalFunctionCheck(evalSavedClosure(2), 17, 'capture');
  evalFunctionCheck(evalSavedClosure(2), 19, 'capture after promotion');
  evalFunctionCheck(evalFunctionAdd.toString(), 'function evalFunctionAdd(x) { return x + evalFunctionVar; }', 'declaration source');
  evalFunctionCheck(evalSavedClosure.toString(), 'function evalFunctionChild(y) { hidden += y; return x + hidden; }', 'closure source');
  evalFunctionCheck(evalFunctions(declarationSource), 7, 'reentry instantiation');
  evalFunctionCheck(evalSavedFactory === evalFunctionFactory, false, 'fresh declaration');
  evalFunctionCheck(evalSavedClosure(1), 20, 'old environment');
  evalFunctionCheck(evalFunctionFactory(10)(1), 16, 'fresh environment');
  var evalStrictClosure = evalFunctions('"use strict"; var strictPrivate = 7; function strictRead() { return strictPrivate; } strictRead');
  for (var k = 0; k < 6; k++) evalFunctionCheck(evalStrictClosure(), 7, 'strict private var');
  evalFunctionCheck(evalFunctions('typeof strictRead'), 'undefined', 'strict declaration isolation');
  evalFunctionCheck(typeof strictPrivate, 'undefined', 'strict var isolation');
  evalFunctionCheck(evalFunctions('1; var ignored; if (true) { 2; }'), 2, 'block completion');
  evalFunctionCheck(evalFunctions('1; try { 2; } finally { 3; }'), 2, 'finally completion');
  evalFunctionCheck(evalFunctions('var i = 0; while (i++ < 3) { i; }'), 3, 'loop completion');
  for (var bad of ['var evalFunctionConflict;', 'function NaN() {}', 'let duplicate; let duplicate;', 'let clash; var clash;']) {
    try { evalFunctions(bad); throw new Error('accepted invalid declaration'); }
    catch (error) { evalFunctionCheck(error.name, bad === 'function NaN() {}' ? 'TypeError' : 'SyntaxError', 'declaration conflict'); }
  }
  var strictCaller = new Function('e', '"use strict"; try { e("throw 42; function keepStrict() {}"); } catch (error) { if (error !== 42) throw error; } try { missingAfterIndirect = 1; } catch (error) { return error.name; }');
  evalFunctionCheck(strictCaller(evalFunctions), 'ReferenceError', 'strictness restoration');
  evalFunctionCheck(delete globalThis.evalFunctionVar, true, 'delete var');
  evalFunctionCheck(delete globalThis.evalFunctionAdd, true, 'delete function');
}
print('tier0 eval functions ok');
