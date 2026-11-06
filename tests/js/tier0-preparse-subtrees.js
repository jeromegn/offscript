function assert(actual, expected) {
    if (actual !== expected) throw new Error(String(actual) + ' !== ' + String(expected));
}
function factory(seed) {
    var seed;
    function middle(delta) {
        let value = seed + delta;
        const step = 2;
        return () => { return () => value += step; };
    }
    var before = seed;
    const read = () => before;
    let change = (value) => { before = value; return read; };
    return [middle, read, change];
}
var first = factory(10), second = factory(20);
var increment = first[0](3)();
assert(increment(), 15);
assert(increment(), 17);
assert(second[0](1)()(), 23);
assert(first[2](40)(), 40);
assert(second[1](), 20);
var arrowFactory = (seed) => { let value = seed; return () => value++; };
var next = arrowFactory(8);
assert(next(), 8);
assert(next(), 9);
function receiver(value) {
    var own = arguments;
    return () => { return () => this.offset + own[0] + value; };
}
assert(receiver.call({offset: 2}, 3)()(), 8);
function target() { return () => new.target; }
assert(target()(), undefined);
assert(new target()(), target);
function hoisted(a) {
    var alias = a;
    function alias() { return a; }
    function read() { return alias; }
    return [read, () => alias];
}
assert(hoisted(7)[0](), 7);
assert(hoisted(9)[1](), 9);
assert(increment.toString(), '() => value += step');
var maybeEval = globalThis.eval;
if (typeof maybeEval === 'function') {
    var rejected = 0;
    for (var text of [
        'function cold() { return () => { let x; let x; }; }',
        'function cold() { function inner(a) { let a; } }',
        'function cold() { return () => { break missing; }; }',
        'function cold() { return () => { "\\7"; "use strict"; }; }',
        'function cold() { return () => /(/; }'
    ]) {
        try { maybeEval(text); } catch (error) { if (error instanceof SyntaxError) rejected++; }
    }
    assert(rejected, 5);
}
print('preparse subtrees ok');
