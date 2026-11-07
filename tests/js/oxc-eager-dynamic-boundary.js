var boundaryEval = globalThis.eval;
if (typeof boundaryEval === 'function' && typeof globalThis.Function === 'function') {
  boundaryEval(`
    function boundaryCheck(actual, expected) {
      if (actual !== expected) throw new Error(String(actual) + ' != ' + String(expected));
    }
    function boundarySyntax(source) {
      try { eval(source); } catch (error) {
        boundaryCheck(error.name, 'SyntaxError'); return;
      }
      throw new Error('missing syntax error');
    }
    boundarySyntax('return 1');
    boundarySyntax('super.m()');
    boundarySyntax('this.#unknown');
    function boundaryTarget() { return eval('new.target'); }
    boundaryCheck(boundaryTarget(), undefined);
    boundaryCheck(new boundaryTarget(), boundaryTarget);
    class BoundaryPrivate {
      #unused;
      method() {
        boundaryCheck(eval('"#"'), '#');
        boundaryCheck(eval('class Local { #value = 31; read() { return this.#value; } } new Local().read()'), 31);
        // Build the token inside nested eval: the outer eval has no private
        // access, but must retain its caller's validation grant.
        try { eval('eval("this." + String.fromCharCode(35) + "unused")'); throw new Error("missing unsupported error"); }
        catch (error) { boundaryCheck(error.name, 'TypeError'); }
        try { eval('eval("this." + String.fromCharCode(35) + "missing")'); throw new Error("missing syntax error"); }
        catch (error) { boundaryCheck(error.name, 'SyntaxError'); }
        return eval('var answer = 23; eval("answer + 1")');
      }
    }
    boundaryCheck(new BoundaryPrivate().method(), 24);
    var boundaryMaker = Function('x', 'return function(y) { return x + y; };');
    boundaryCheck(boundaryMaker(5)(7), 12);
    boundaryCheck(boundaryMaker.toString(), 'function anonymous(x\\n) {\\nreturn function(y) { return x + y; };\\n}');
    var boundaryEffects = 0;
    function boundaryInvalid() { boundaryEffects++; return 0; }
    for (var boundarySource of [
      'boundaryInvalid() = (boundaryEffects += 10)',
      'boundaryInvalid() += (boundaryEffects += 10)',
      '++boundaryInvalid()', 'boundaryInvalid()--',
      'for (boundaryInvalid() in { x: 1 }) {}',
      'for (boundaryInvalid() of [1]) {}'
    ]) {
      boundaryEffects = 0;
      try { eval(boundarySource); throw new Error('missing ReferenceError'); }
      catch (error) { boundaryCheck(error.name, 'ReferenceError'); }
      boundaryCheck(boundaryEffects, 1);
    }
    boundaryEffects = 0;
    boundarySyntax('boundaryInvalid() ||= 1');
    boundaryCheck(boundaryEffects, 0);
    function boundaryLocal() {
      var value = 10;
      return eval('function capture() { return value; } capture()');
    }
    boundaryCheck(boundaryLocal(), 10);
  `);
}
print('oxc eager dynamic boundary ok');
