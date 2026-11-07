function check(actual, expected) {
    if (actual !== expected) throw new Error(String(actual) + ' !== ' + String(expected));
}
// Whole-module regressions also run without the host dynamic compiler.
if (typeof globalThis.eval === 'function') {
    var outer = Function('x', 'return function inner(y) { return x + y; };');
    var source = 'function anonymous(x\n) {\nreturn function inner(y) { return x + y; };\n}';
    check(outer.toString(), source);
    for (var n = 0; n < 5; n++) check(outer(n)(3), n + 3);
    check(outer.toString(), source);
    check(outer(4).toString(), 'function inner(y) { return x + y; }');
    globalThis.anonymous = 41;
    check(Function('return anonymous;')(), 41);
    delete globalThis.anonymous;
    check(Function('return typeof anonymous;')(), 'undefined');
    var unicode = Function('𐐀', 'return () => "😀" + 𐐀;');
    check(unicode('!')(), '😀!');
    check(unicode('!').toString(), '() => "😀" + 𐐀');
    check(unicode.toString(), 'function anonymous(𐐀\n) {\nreturn () => "😀" + 𐐀;\n}');
    var withEval = Function('x', 'return eval("x + arguments[0]");');
    check(withEval(6), 12);
    var withClass = Function('x', 'return new (class { #x = x; get() { return this.#x; } })();');
    check(withClass(7).get(), 7);
    var Generator = (function* () {}).constructor;
    var generator = Generator('x', 'yield x; return x + 1;');
    for (var j = 0; j < 5; j++) {
        var iterator = generator(j);
        check(iterator.next().value, j);
        check(iterator.next().value, j + 1);
    }
    check(generator.toString(), 'function* anonymous(x\n) {\nyield x; return x + 1;\n}');
    var Async = (async function () {}).constructor;
    var asyncFunction = Async('x', 'return x + 2;');
    check(asyncFunction.toString(), 'async function anonymous(x\n) {\nreturn x + 2;\n}');
    for (var k = 0; k < 5; k++) asyncFunction(8).then(function (value) { check(value, 10); });
    var AsyncGenerator = (async function* () {}).constructor;
    var asyncGenerator = AsyncGenerator('x', 'yield x + 3;');
    check(asyncGenerator.toString(), 'async function* anonymous(x\n) {\nyield x + 3;\n}');
    for (var m = 0; m < 5; m++) asyncGenerator(9).next().then(function (result) { check(result.value, 12); });
    for (var Constructor of [Function, Generator, Async, AsyncGenerator]) {
        var rejected = false;
        try { Constructor('a)', 'return 0;'); } catch (error) { rejected = error instanceof SyntaxError; }
        check(rejected, true);
    }
}
print('ok');
