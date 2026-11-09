// Whole-module regressions have no dynamic compiler.
var unicodeEval = globalThis.eval;
if (typeof unicodeEval === 'function') {
    for (var prefixLength = 0; prefixLength < 17; prefixLength++) {
        var prefix = '/*' + 'x'.repeat(prefixLength) + '日本語😀*/';
        var text = 'é日本語😀';
        if (unicodeEval(prefix + JSON.stringify(text)) !== text) throw Error('unicode eval');
        if (unicodeEval(prefix + '`日本語 ${1 + 2} 😀`') !== '日本語 3 😀') throw Error('unicode template');
        var body = prefix + 'return "é日本語😀" + x;';
        var fn = Function('x', body);
        if (fn('!') !== text + '!') throw Error('unicode Function');
        if (fn.toString() !== 'function anonymous(x\n) {\n' + body + '\n}') throw Error('unicode source');
    }
    // Also cross the expression-cache source limit and the narrowing block boundary.
    var longPrefix = '/*' + 'x'.repeat(8191) + '😀*/';
    if (unicodeEval(longPrefix + '({"日本語": "é😀"})')['日本語'] !== 'é😀') throw Error('large unicode eval');
    var densePrefix = '/*' + '日本語😀'.repeat(1024) + '*/';
    if (unicodeEval(densePrefix + '`é ${2 + 3} 😀`') !== 'é 5 😀') throw Error('dense unicode eval');
    var mixedPrefix = '/*' + 'éxxx'.repeat(1024) + '*/';
    if (unicodeEval(mixedPrefix + '"日本語😀"') !== '日本語😀') throw Error('mixed unicode eval');
}
print('eval unicode source ok');
