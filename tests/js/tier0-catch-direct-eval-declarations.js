// Parentheses retain a direct eval reference; the guard skips unavailable module eval.
if (typeof globalThis.eval === 'function') {
    function catchEvalDeclarations() {
        try { throw 7; } catch (catchName) {
            (eval)('var catchName;');
            (eval)('function catchName() {}');
            (eval)('function* catchName() {}');
            (eval)('async function catchName() {}');
            (eval)('async function* catchName() {}');
            (eval)('for (var catchName; false;) {}');
            (eval)('for (var catchName in []) {}');
            (eval)('for (var catchName of []) {}');
            if (catchName !== 7) throw new Error('eval changed catch parameter');
        }
    }
    for (var catchEvalIteration = 0; catchEvalIteration < 4; catchEvalIteration++) {
        catchEvalDeclarations();
    }
    var destructuredRejected = false;
    try { throw {blocked: 1}; } catch ({blocked}) {
        try { (eval)('var blocked;'); } catch (error) {
            destructuredRejected = error instanceof SyntaxError;
        }
    }
    if (!destructuredRejected) throw new Error('destructured catch must remain lexical');
}
