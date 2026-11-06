var canEval = false;
try { canEval = (0, eval)('1') === 1; } catch (_) {}
if (canEval) {
  (0, eval)(`
function nativeEval(value) {
    let saved = value;
    {
      let block = 5;
      eval('var injected = saved + block');
    }
    eval('arguments[0] += 1');
    var arrow = () => eval('[this, arguments[0], new.target, saved]');
    var observe = () => saved;
    eval('saved += 2');
    return [injected, value, arrow, observe];
  }
  function parameterEval(value = eval('var parameterOnly = 7; () => parameterOnly')) {
    var parameterOnly = 9;
    return [value(), parameterOnly];
  }
  function shadowed(eval) { return (eval)(2); }
if (canEval) {
  var receiver = {};
  for (var i = 0; i < 4; i++) {
    var result = nativeEval.call(receiver, 3), values = result[2]();
    if (result[0] !== 8 || result[1] !== 4 || result[3]() !== 5) throw Error('eval scope and mapping');
    if (values[0] !== receiver || values[1] !== 4 || values[2] !== undefined || values[3] !== 5) throw Error('eval arrow lexical context');
  }
  for (var j = 0; j < 4; j++) {
    var pair = parameterEval();
    if (pair[0] !== 7 || pair[1] !== 9) throw Error('parameter eval environment');
  }
  for (var k = 0; k < 4; k++) if (shadowed(x => x + 1) !== 3) throw Error('shadowed eval');
}
`);
}
print('native eval ok');
