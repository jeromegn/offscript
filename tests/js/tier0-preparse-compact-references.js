function check(actual, expected) {
    if (actual !== expected) throw new Error(String(actual) + ' != ' + String(expected));
}
var shared = 3;
function factory(seed) {
    let local = seed;
    function update(value) { local += value; shared = local; return local; }
    function read() { return local + shared; }
    return [update, read];
}
var pair = factory(4);
check(pair[0](2), 6);
check(pair[1](), 12);
check(pair[0](3), 9);
check(pair[1](), 18);
function argumentClosure(value) {
    return () => { return argum\u0065nts[0] + value + shared; };
}
check(argumentClosure(5)(), 19);
class Holder {
    constructor(value) { this.value = value; }
    read(value) { return () => { return this.value + arguments[0] + shared; }; }
}
check(new Holder(7).read(2)(), 18);
function spellings(π) { return π + shared + '😀'.length; }
check(spellings(4), 15);
function absent() { return typeof compactPacketMissingName; }
check(absent(), 'undefined');
if (typeof globalThis.eval === 'function') {
    for (var source of [
        'class C { field = () => { return arguments; }; }',
        'class C { field = () => { return argum\\u0065nts; }; }',
        'class C { static { (() => { return arguments; })(); } }'
    ]) {
        var caught = false;
        try { globalThis.eval(source); }
        catch (error) { caught = error instanceof SyntaxError; }
        check(caught, true);
    }
}
print('compact references ok');
