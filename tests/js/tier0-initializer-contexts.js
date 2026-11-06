// Ordinary whole-module hosts cannot lower direct eval. The focused Rust
// test also extracts this source to exercise the direct data entry.
var contextEval = globalThis.eval;
if (typeof contextEval === 'function') {
  contextEval(`
// tier0-context-source
function same(actual, expected, label) { if (actual !== expected) throw Error(label + ': ' + actual); }
function duplicate(value, value) { return value; }
var initialized = 0;
class InitializerContext {
  big = 0x123456789abcdef0123456789abcdefn;
  duplicate = duplicate;
  field = typeof globalThis.eval === 'function' ? eval('4') : 4;
  arrow = () => {
    if (typeof globalThis.eval !== 'function' || typeof __tier0InitializerChecks === 'undefined') return;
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
// tier0-context-end
`);
} else { print('tier0 initializer contexts ok'); }
