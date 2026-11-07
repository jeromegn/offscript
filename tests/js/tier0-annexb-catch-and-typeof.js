function check(value, message) {
    if (!value) throw new Error(message);
}
function catchFunctionCopy() {
    check(f === undefined, 'hoisted function starts undefined');
    try { throw null; } catch (f) {
        { function f() { return 123; } }
    }
    check(typeof f === 'function', 'copy crosses simple catch parameter');
    check(f() === 123, 'copied function value');
}
function lexicalBlocksHoist() {
    function referenceError(callback) {
        try { callback(); } catch (error) {
            check(error instanceof ReferenceError, 'expected ReferenceError');
            return;
        }
        throw new Error('expected throw');
    }
    referenceError(function () { f; });
    { let f = 123; { function f() {} } }
    referenceError(function () { f; });
    check(typeof f === 'undefined', 'lexical block prevents var hoisting');
}
for (var iteration = 0; iteration < 4; iteration++) {
    lexicalBlocksHoist();
    catchFunctionCopy();
}
function destructuredCatchDoesNotHoist() {
    try { throw { f: 7 }; } catch ({ f }) {
        { function f() { return 123; } }
    }
    check(typeof f === 'undefined', 'destructured catch suppresses var copy');
}
function catchWithLexicalDoesNotHoist() {
    try { throw 7; } catch (f) {
        { let f = 8; { function f() {} } }
    }
    check(typeof f === 'undefined', 'intervening lexical still suppresses copy');
}
for (var catchIteration = 0; catchIteration < 4; catchIteration++) {
    destructuredCatchDoesNotHoist();
    catchWithLexicalDoesNotHoist();
}
