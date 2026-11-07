function nestedScopeCheck(actual, expected) {
  if (actual !== expected) throw new Error(String(actual) + ' != ' + String(expected));
}
if (typeof globalThis.eval === 'function') {
  var nestedScopeEval = new Function('source', 'return eval(source);');
  for (var scopeRound = 0; scopeRound < 3; scopeRound++) {
    nestedScopeCheck(nestedScopeEval("eval('var nestedLocal = 2;'); typeof nestedLocal"), 'number');
    nestedScopeCheck(typeof nestedLocal, 'undefined');
    nestedScopeCheck(nestedScopeEval('"use strict"; eval("var nestedStrictLocal = 2;"); typeof nestedStrictLocal'), 'undefined');
    nestedScopeCheck(typeof nestedStrictLocal, 'undefined');
    nestedScopeCheck(nestedScopeEval('"use strict"; var strictRoot = 5; eval("typeof strictRoot")'), 'number');
    nestedScopeCheck(typeof strictRoot, 'undefined');
    nestedScopeCheck(nestedScopeEval('var outer = 3; eval("let outer = 4; eval(\\\"var nestedCaptured = outer;\\\")"); outer + nestedCaptured'), 7);
    nestedScopeCheck(typeof nestedCaptured, 'undefined');
  }
}
print('nested eval variable scope ok');
