function same(actual, expected, label) { if (actual !== expected) throw Error(label + ': ' + actual); }
function duplicate(value, value) { return value; }
var initialized = 0;
class InitializerContext {
  big = 0x123456789abcdef0123456789abcdefn;
  duplicate = duplicate;
  field = typeof globalThis.eval === 'function' ? eval('4') : 4;
  arrow = () => {
    if (typeof globalThis.eval !== 'function') return;
    same(eval('new.target'), undefined, 'field arrow new.target');
    var caught = false;
    try { eval('arguments'); } catch (error) { caught = error instanceof SyntaxError; }
    same(caught, true, 'field arrow arguments early error');
  };
  static { debugger; initialized++; }
}
for (var i = 0; i < 4; i++) {
  var value = new InitializerContext();
  same(value.big.toString(16), '123456789abcdef0123456789abcdef', 'bigint initializer');
  same(value.duplicate(1, i), i, 'duplicate function initializer');
  same(value.field, 4, 'eval initializer');
  value.arrow();
}
same(initialized, 1, 'static block executed once');
print('tier0 initializer contexts ok');
