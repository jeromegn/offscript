// Direct eval stays in source text so ordinary whole-module runs can lower this fixture.
var oxcEval = globalThis.eval;
if (typeof oxcEval === 'function') {
  oxcEval(`
function check(value, expected) {
  if (value !== expected) throw new Error(String(value) + ' != ' + String(expected));
}
function syntax(thunk) {
  try { thunk(); } catch (error) { check(error.name, 'SyntaxError'); return; }
  throw new Error('missing SyntaxError');
}
var indirect = globalThis.eval;
if (typeof indirect === 'function') {
  syntax(function () { indirect('return 1'); });
  syntax(function () { indirect('new.target'); });
  syntax(function () { indirect('using resource = null'); });
  syntax(function () { indirect('let repeated; let repeated;'); });
  syntax(function () { indirect('/(/'); });
  syntax(function () { indirect('/x/gg'); });
  syntax(function () { indirect('"use strict"; with ({}) {}'); });
  check(indirect('"use strict"; var await = 17; await'), 17);
  check(indirect('"use strict"; <!-- classic comment\\n 19'), 19);
  function strictEval() {
    'use strict';
    syntax(function () { eval('with ({}) {}'); });
    return eval('var await = 23; await');
  }
  check(strictEval(), 23);
  function target() { return eval('new.target'); }
  check(target(), undefined);
  check(new target(), target);
  class Private {
    #known;
    method() {
      syntax(function () { eval('this.#missing'); });
      // Private eval execution still needs its caller's private environment.
      // Valid syntax must reach that lowering limitation as TypeError.
      try { eval('this.#known'); throw new Error('missing unsupported error'); }
      catch (error) { check(error.name, 'TypeError'); }
    }
  }
  new Private().method();
}
if (typeof globalThis.Function === 'function') {
  syntax(function () { Function('a,a', '"use strict";'); });
  syntax(function () { Function('a = 1', '"use strict";'); });
  syntax(function () { Function('a) { return 1 } /*', '*/'); });
  syntax(function () { Function('return /(/;'); });
  check(Function('return new.target')(), undefined);
  check(Function('"use strict"; var await = 29; return await')(), 29);
}
if (typeof globalThis.Function === 'function') {
  var GeneratorFunction = Object.getPrototypeOf(function* () {}).constructor;
  var AsyncFunction = Object.getPrototypeOf(async function () {}).constructor;
  var AsyncGeneratorFunction = Object.getPrototypeOf(async function* () {}).constructor;
  syntax(function () { GeneratorFunction('yield', ''); });
  syntax(function () { AsyncFunction('await', ''); });
  syntax(function () { AsyncGeneratorFunction('yield', ''); });
  syntax(function () { AsyncGeneratorFunction('await', ''); });
}

var targetEffects = 0;
function invalidTarget() { targetEffects += 1; return {}; }
try { invalidTarget() = (targetEffects += 10); throw new Error('missing ReferenceError'); }
catch (error) { check(error.name, 'ReferenceError'); }
check(targetEffects, 1);

`);
}
print('oxc early errors');
