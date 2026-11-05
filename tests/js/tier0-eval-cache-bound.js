var boundEval = globalThis.eval, boundValue = 7;
function fillEvalCache() {
  for (var index = 0; index < 132; index++) {
    if (boundEval(index + ' + boundValue') !== index + 7) throw new Error('cache bound result');
  }
  return 'filled';
}
if (typeof boundEval === 'function') {
// The parent bytecode and its object literal stay live while the child fills
// the cache. It must resume correctly after native fallbacks begin.
var boundResult = boundEval('({ phase: fillEvalCache(), value: boundValue + 1 })');
if (boundResult.phase !== 'filled' || boundResult.value !== 8) throw new Error('active bytecode overwritten');
boundValue = 10;
if (boundEval('0 + boundValue') !== 10) throw new Error('old cached program');
if (boundEval('500 + boundValue') !== 510) throw new Error('new native fallback');
}
print('eval cache bound ok');
