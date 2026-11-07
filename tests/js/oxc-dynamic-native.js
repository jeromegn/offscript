// Whole-module runs have no dynamic compiler; linked runs exercise this path.
var available = false;
try { available = Function('return 1')() === 1; } catch (error) {}
if (available) {
    function check(value, expected) {
        if (JSON.stringify(value) !== JSON.stringify(expected)) throw new Error('dynamic native result');
    }
    globalThis.anonymous = 17;
    var source = '/* λ😀 */ return function inner(y) { return x + y + anonymous; };';
    var factory = Function('x', source);
    check(factory.toString(), 'function anonymous(x\n) {\n' + source + '\n}');
    var child = factory(3);
    check(child(4), 24);
    check(child.toString(), 'function inner(y) { return x + y + anonymous; }');
    delete globalThis.anonymous;
    var evalFactory = Function('value', 'var own = 1; eval("var added = value + 2; let cell = 3; function read() { return added + cell; }"); return [added, eval("typeof cell"), read()];');
    check(evalFactory(5), [7, 'undefined', 10]);
    var strict = Function('value', '"use strict"; return eval("var value = 9; value") + value;');
    check(strict(4), 13);
    var objectScope = Function('value', 'with ({ x: 4 }) { return eval("x + arguments[0]"); }');
    check(objectScope(3), 7);
    var PrivateScope = Function('return class { #value = 3; run(value) { return eval("value + 1"); } nested(value) { return eval("eval(\'value + 2\')"); } };')();
    check(new PrivateScope().run(4), 5);
    check(new PrivateScope().nested(5), 7);
    var indirect = globalThis.eval;
    check(indirect('var nativeEvalOnly = 3; let hiddenEvalOnly = 4; nativeEvalOnly + hiddenEvalOnly;'), 7);
    check(indirect('typeof hiddenEvalOnly'), 'undefined');
    check(delete globalThis.nativeEvalOnly, true);
    check(indirect("var nativeOrderZ = 1, nativeOrderA = 2; Object.keys(globalThis).filter(function (key) { return key === 'nativeOrderZ' || key === 'nativeOrderA'; }).join('|');"), 'nativeOrderZ|nativeOrderA');
    delete globalThis.nativeOrderZ;
    delete globalThis.nativeOrderA;
    var Generator = Object.getPrototypeOf(function* () {}).constructor;
    var generated = Generator('x', 'yield x; return x + 1;');
    check(generated.toString(), 'function* anonymous(x\n) {\nyield x; return x + 1;\n}');
    var values = generated(8);
    check(values.next(), { value: 8, done: false });
    check(values.next(), { value: 9, done: true });
    var Async = Object.getPrototypeOf(async function () {}).constructor;
    Async('x', 'return await x + 1;')(10).then(function (value) {
        check(value, 11);
        print('ok');
    });
} else {
    print('ok');
}
