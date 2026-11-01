var importResolutionValue = 3;
function importResolutionRead() { return importResolutionValue; }
function importResolutionText(value) { return String(value).toUpperCase(); }
function importResolutionKeys(value) { return Object.keys(value).join(','); }
if (importResolutionRead() !== 3 || importResolutionText('cache') !== 'CACHE' ||
    importResolutionKeys({first: 1, second: 2}) !== 'first,second')
  throw new Error('ordinary imported helpers');
importResolutionValue = 11;
if (importResolutionRead() !== 11) throw new Error('mutable global binding');

// The explicit dynamic/lazy unit test enables this branch. The ordinary
// whole-module regression host keeps dynamic source compilation disabled.
if (typeof importResolutionDynamic !== 'undefined' && importResolutionDynamic) {
  var read = Function('return importResolutionValue;');
  var update = Function('value', 'importResolutionValue = value; return importResolutionValue;');
  var text = Function('value', 'return String(value).toUpperCase();');
  var regex = Function("return /a+/.test('aaa');");
  var nested = Function("return Function('return importResolutionValue + 1;')();");
  if (read() !== 11 || update(23) !== 23 || read() !== 23 ||
      text('runtime') !== 'RUNTIME' || !regex() || nested() !== 24)
    throw new Error('dynamic imported helpers');
  try { Function('return )'); throw new Error('missing syntax failure'); }
  catch (error) { if (!(error instanceof SyntaxError)) throw error; }
  if (read() !== 23) throw new Error('imports after rejected dynamic code');
}
print('runtime import resolution ok');
