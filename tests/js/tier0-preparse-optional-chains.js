function check(actual, expected) {
    if (actual !== expected) throw new Error('optional preparsing: ' + actual + ' != ' + expected);
}
function make(seed) {
    let state = seed;
    return function (input, key) {
        const read = () => state;
        state += input?.[key]?.(read()) || 0;
        return [state, input?.missing?.field, delete input?.spare];
    };
}
const object = {value: function (n) { return this.offset + n; }, offset: 3, spare: 1};
const step = make(2);
check(step(null, 'value').join(','), '2,,true');
check(step(object, 'value').join(','), '7,,true');
check('spare' in object, false);
function syntax(input) {
    return [new C()?.field, (input?.child).value, input?.method().value];
}
function C() { this.field = 9; }
check(syntax({child: {value: 8}, method: function () { return {value: 7}; }}).join(','), '9,8,7');
function assignment(input) { (input?.child).value++; return input.child.value; }
check(assignment({child: {value: 4}}), 5);
var maybeEval = globalThis.eval;
if (typeof maybeEval === 'function') {
    for (const source of [
        'function f() { return new C?.x; }',
        'function f() { return o?.x.y = 1; }',
        'function f() { return o?.x++; }',
        'function f() { return ++o?.x; }',
        'function f() { return (o?.x) = 1; }',
        'function f() { return o?.x`tag`; }'
    ]) {
        let caught = false;
        try { maybeEval(source); } catch (e) { caught = e instanceof SyntaxError; }
        check(caught, true);
    }
}
print('preparse optional chains ok');
