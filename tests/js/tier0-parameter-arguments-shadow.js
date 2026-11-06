function assert(value, expected) {
    if (value !== expected) throw new Error(value + ' !== ' + expected);
}
function lexical(value = arguments[1]) {
    let arguments = 5;
    return [value, arguments];
}
function constant(value = arguments[1]) {
    const arguments = 6;
    return [value, arguments];
}
function declaration(value = arguments[1]) {
    function arguments() { return 7; }
    return [value, arguments()];
}
function rest(...values) { let arguments = values.length; return arguments; }
function literal(value = 7) { let arguments = value; return arguments; }
assert(rest(1, 2), 2);
assert(literal(), 7);
function escaping(read = () => arguments[1]) {
    let arguments = 5;
    return read;
}
assert(lexical(undefined, 8).join(','), '8,5');
assert(constant(undefined, 8).join(','), '8,6');
assert(declaration(undefined, 8).join(','), '8,7');
assert(escaping(undefined, 9)(), 9);
var maybeEval = globalThis.eval;
if (typeof maybeEval === 'function') {
    var native = maybeEval('(function (value = arguments[1]) { var exact = 0n; let arguments = 5; return [value, arguments]; })');
    assert(native(undefined, 8).join(','), '8,5');
}
print('parameter arguments shadow ok');
