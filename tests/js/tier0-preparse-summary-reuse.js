function assert(value, expected) {
    if (value !== expected) throw new Error(value + ' !== ' + expected);
}
// The optional chain rejects the parent after both children were validated.
function rejectedParent(seed) {
    let value = seed;
    function update(delta) { value += delta; return value; }
    const read = () => { return value + this.offset; };
    const extra = ({value})?.value;
    return [update, read, extra];
}
const pair = rejectedParent.call({offset: 3}, 7);
assert(pair[0](2), 9);
assert(pair[1](), 12);
assert(pair[2], 7);
// Rejected nested parents leave valid grandchildren available to the retry.
function outer(seed) {
    function middle(delta) {
        function inner() { return seed + delta; }
        return ({inner})?.inner;
    }
    return ({middle})?.middle;
}
assert(outer(10)(4)(), 14);
var maybeEval = globalThis.eval;
if (typeof maybeEval === 'function') {
    for (const source of [
        'function outer() { function valid() { return outside; } let x; let x; }',
        'function outer() { function invalid() { return 1e; } return obj?.x; }',
        'function outer() { "\\7"; "use strict"; function inner(a) { var a; return a; } }',
        'function outer() { function inner() { return 1; } return {x = 1}; }',
        'function outer() { const arrow = () => { return 1; }; break; }'
    ]) {
        let rejected = false;
        try { maybeEval(source); } catch (error) { rejected = error instanceof SyntaxError; }
        assert(rejected, true);
    }
}
print('preparse summary reuse ok');
