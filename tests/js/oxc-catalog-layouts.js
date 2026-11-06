function layoutCheck(value, label) { if (!value) throw Error(label); }
function layoutExercise() {
    // The parameter cell and the body's independent copy must not alias.
    function split(a = () => a) {
        var a;
        const original = a;
        a = 19;
        return [original() === original, a];
    }
    const copied = split();
    layoutCheck(copied[0] && copied[1] === 19, 'parameter/body cells');
    const closures = [];
    for (let i = 0; i < 3; i++) {
        let shadow = i;
        closures.push(() => shadow);
    }
    layoutCheck(closures.map(f => f()).join() === '0,1,2', 'iteration lifetimes');
    let outer = 11;
    try { throw 7; } catch (outer) {
        closures.push(() => outer);
    }
    layoutCheck(outer === 11 && closures[3]() === 7, 'catch shadow');
    const recursive = function self(n) { return n ? self(n - 1) + 1 : 0; };
    layoutCheck(recursive(3) === 3, 'named expression');
    function argumentsOwner(x) {
        const read = () => arguments[0];
        arguments[0] = 13;
        return [read, () => x];
    }
    function argumentsShadow() {
        { let arguments = 0; layoutCheck(arguments === 0, 'block arguments'); }
        return () => arguments[0];
    }
    layoutCheck(argumentsShadow(31)() === 31, 'implicit arguments beside lexical shadow');
    function defaultArgumentsShadow(a = 0) {
        { let arguments = 0; }
        return () => arguments[0];
    }
    layoutCheck(defaultArgumentsShadow(37)() === 37, 'parameter environment arguments');
    const args = argumentsOwner(1);
    layoutCheck(args[0]() === 13 && args[1]() === 13, 'captured mapped arguments');
    function argumentsBlock(x) {
        { function arguments() {} }
        return [x, Object.prototype.toString.call(arguments)];
    }
    layoutCheck(argumentsBlock(4).join() === '4,[object Arguments]', 'Annex B arguments');
    class Holder {
        static { let cell = 23; this.read = () => cell; }
        value = () => outer;
    }
    layoutCheck(Holder.read() === 23 && new Holder().value() === 11, 'initializer scopes');
}
for (let attempt = 0; attempt < 4; attempt++) layoutExercise();
// Dynamic compilation is optional for the ordinary module regression harness.
var layoutEval = globalThis.eval;
if (typeof layoutEval === 'function') {
    const nestedEval = layoutEval("(function () { let within = 29; return () => eval('within'); })");
    layoutCheck(nestedEval()() === 29, 'nested eval capture');
}
print('catalog layouts ok');
