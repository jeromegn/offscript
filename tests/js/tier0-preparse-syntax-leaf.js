function check(actual, expected) {
    if (actual !== expected) throw new Error(String(actual) + ' !== ' + String(expected));
}
var external = 2;
var table = {field: 5};
function leaf(a) {
    'custom directive'; 'use strict';
    var local = a * external;
    let value = table.field;
    const step = 2;
    if (local > 0) { value += local; } else value = -1;
    while (local > 0) {
        local--;
        if (local === 2) continue;
        if (local === 1) break;
        value += step;
    }
    do { value++; } while (value < 4)
    return value + this.offset;
}
check(leaf.call({offset: 3}, 2), 15);
check(leaf.call({offset: 3}, 0), 7);
check(leaf.call({offset: 1}, 2), 13);
function mapped(a) { arguments[0] = a + 2; return a; }
check(mapped(3), 5);
check(mapped(8), 10);
function strictArguments(a) { 'use strict'; arguments[0] = a + 2; return a; }
check(strictArguments(3), 3);
function hoisted(a) { var a; return typeof local + a; var local = 1; }
check(hoisted(4), 'undefined4');
function references(a) {
    external = a;
    external += 2;
    return ('field' in table) && table.field + external;
}
check(references(10), 17);
check(external, 12);
function arrays(a) { return [a, , ...[2, 3], table.field]; }
check(arrays(1).join(','), '1,,2,3,5');
function receiver(a) {
    var retained = a;
    return (value) => { retained += value; return retained + this.offset + arguments[0]; };
}
var closure = receiver.call({offset: 2}, 3);
check(closure(1), 9);
check(closure(2), 11);
function assignment(a) { return (a > 2 ? external += a : external = a), external; }
check(assignment(1), 1);
check(assignment(4), 5);
check(mapped.toString(), 'function mapped(a) { arguments[0] = a + 2; return a; }');
var maybeEval = globalThis.eval;
if (typeof maybeEval === 'function') {
    var failures = 0;
    var invalid = [
        'function cold(a) { let a; }',
        'function cold() { if (true) var x; let x; }',
        'function cold() { const x; }',
        'function cold() { return a + b = c; }',
        'function cold() { return a ?? b || c; }',
        'function cold() { throw\n1; }',
        'function cold() { "use strict"; arguments = 1; }',
        'class Cold { field = () => { return arguments; }; }',
        'class Cold { static { (() => { return arguments; })(); } }'
    ];
    for (var source of invalid) {
        try { maybeEval(source); } catch (error) { if (error instanceof SyntaxError) failures++; }
    }
    check(failures, invalid.length);
}
print('syntax-only leaves ok');
