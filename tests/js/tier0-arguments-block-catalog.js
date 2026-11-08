function check(value, label) { if (!value) throw new Error(label); }

// Annex B's var copy must not replace a function's implicit arguments object.
// The catalog must count outer references as implicit arguments uses even
// when Oxc resolves them to the root block-function symbol.
function blockArguments(a) {
    const before = arguments;
    { function arguments() {} check(typeof arguments === 'function', 'block'); }
    check(before === arguments, 'identity');
    arguments[0] = 17;
    return a;
}
function capturedBlockArguments(a) {
    { function arguments() {} }
    return () => arguments[0];
}
function switchArguments(a) {
    switch (0) {
        case 0: function arguments() {} break;
    }
    return arguments[0];
}
function nestedBlockArguments(a) {
    { { function arguments() {} } }
    return arguments[0];
}
function lexicalArguments(a) {
    { let arguments = 23; check(arguments === 23, 'lexical'); }
    return () => arguments[0];
}
function varArguments(a) { var arguments; return arguments[0]; }
function declaredArguments() { function arguments() { return 29; } return arguments(); }
function nonSimpleDeclaredArguments(a = 0) {
    function arguments() { return 53; }
    return arguments();
}
function unmappedBlockArguments(a = 0) {
    { function arguments() {} }
    arguments[0] = 61;
    return [a, arguments[0]];
}
for (let i = 0; i < 4; i++) {
    check(blockArguments(1) === 17, 'mapped parameter');
    check(capturedBlockArguments(31)() === 31, 'captured');
    check(switchArguments(37) === 37, 'switch');
    check(nestedBlockArguments(41) === 41, 'nested block');
    check(lexicalArguments(43)() === 43, 'lexical beside implicit');
    check(varArguments(47) === 47, 'var alias');
    check(declaredArguments() === 29, 'body declaration');
    check(nonSimpleDeclaredArguments() === 53, 'non-simple body declaration');
    check(unmappedBlockArguments(59).join() === '59,61', 'unmapped parameter');
}
print('block arguments catalog ok');
