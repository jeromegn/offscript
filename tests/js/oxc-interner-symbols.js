// Exercise the same spelling through UTF-8 identifiers and UTF-16 literals.
var internerNames = { café: 17, '\ud800': 23, '\udc00': 29, '🙂': 31 };
if (internerNames['caf\u00e9'] !== 17 || internerNames.café !== 17) throw new Error('identifier encoding');
if (internerNames['\ud800'] !== 23 || internerNames['\udc00'] !== 29) throw new Error('surrogate identity');
if (internerNames['\ud83d\ude42'] !== 31) throw new Error('paired surrogate identity');
var internerKeys = Object.keys(internerNames);
if (internerKeys.join('|') !== 'café|\ud800|\udc00|🙂') throw new Error('key order');
function internerFactory(café) { return function internerReader() { return café + internerNames['🙂']; }; }
if (internerFactory(7)() !== 38) throw new Error('captured symbol');
if (typeof globalThis.eval === 'function') {
    var internerEval = globalThis.eval;
    if (internerEval('var café = 41; café + ({"\\ud800": 1})["\\ud800"]') !== 42) throw new Error('eval symbols');
}
print('interner symbols ok');
