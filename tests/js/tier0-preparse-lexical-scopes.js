function assert(value, expected) {
    if (value !== expected) throw new Error(value + ' !== ' + expected);
}
var shared = 100;
function scoped(seed) {
    let value = seed;
    let result = [];
    {
        let value = seed + 10;
        result.push(() => ++value);
        {
            const shared = 30;
            result.push(() => value + shared);
        }
    }
    {
        const value = seed + 20;
        result.push(() => value);
    }
    result.push(() => ++value);
    result.push(() => shared);
    return result;
}
var values = scoped(2);
assert(values[0](), 13);
assert(values[1](), 43);
assert(values[2](), 22);
assert(values[3](), 3);
assert(values[0](), 14);
assert(values[1](), 44);
assert(values[4](), 100);
function loops() {
    let result = [];
    for (let i = 0; i < 3; i++) result.push(() => i);
    for (const i of [7, 8]) { result.push(() => i); }
    for (const i in {a: 1, b: 2}) { result.push(() => i); }
    return result;
}
for (var repetition = 0; repetition < 5; repetition++) {
    assert(loops().map(f => f()).join(','), '0,1,2,7,8,a,b');
    var fresh = scoped(repetition);
    assert(fresh[0](), repetition + 11);
    assert(fresh[1](), repetition + 41);
    assert(fresh[2](), repetition + 20);
    assert(fresh[3](), repetition + 1);
}

function switches(key) {
    switch (key) {
        case 0: { const shared = 5; return () => shared; }
        case 1: const shared = 6; return () => shared;
        default: return () => 9;
    }
}
assert(switches(0)(), 5);
assert(switches(1)(), 6);
assert(switches(2)(), 9);
function leaf() {
    var total = shared;
    { let shared = 1; total += shared; }
    { let shared = 2; total += shared; }
    return total + shared;
}
assert(leaf(), 203);
var maybeEval = globalThis.eval;
if (typeof maybeEval === 'function') {
    for (const source of [
        'function f() { { var x; let x; } return () => x; }',
        'function f() { { let x; { var x; } } return () => x; }',
        'function f() { { let x; let x; } return () => x; }',
        'function f() { let x; { var x; } return () => x; }',
        'function f() { for (let x of list) { var x; } return () => x; }'
    ]) {
        let rejected = false;
        try { maybeEval(source); } catch (error) { rejected = error instanceof SyntaxError; }
        assert(rejected, true);
    }
}
print('preparse lexical scopes ok');
