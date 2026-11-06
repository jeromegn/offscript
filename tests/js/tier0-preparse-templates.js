function check(actual, expected) {
    if (actual !== expected) throw new Error('preparse template: ' + actual + ' != ' + expected);
}
function make(seed) {
    let state = seed;
    return function (input) {
        state += input?.step || 1;
        return `${state}:${input?.value}:${`nested=${state}`}`;
    };
}
const format = make(2);
check(format({step: 3, value: 'x'}), '5:x:nested=5');
check(format(null), '6:undefined:nested=6');
function multiline(value) { return `first
${value}
last`; }
check(multiline(4), 'first\n4\nlast');
function escaped(value) { return `\u{1F600}\n${value}`; }
check(escaped(3), '\u{1F600}\n3');
function tagged(value) {
    const tag = function (strings, input) { return strings[0] + input + strings[1]; };
    return tag
    `left=${value}:right`;
}
check(tagged(9), 'left=9:right');
function noIn(object) { for (var key = `${'field' in object}` in {true: 1}) return key; }
check(noIn({field: 1}), 'true');
var maybeEval = globalThis.eval;
if (typeof maybeEval === 'function') {
    for (const source of [
        'function f() { return o?.x\n`tag`; }',
        'function f() { return `\\xZZ`; }',
        'function f() { return `bad ${}`; }',
        'function f() { return `bad ${1`; }'
    ]) {
        let caught = false;
        try { maybeEval(source); } catch (e) { caught = e instanceof SyntaxError; }
        check(caught, true);
    }
}
print('preparse templates ok');
