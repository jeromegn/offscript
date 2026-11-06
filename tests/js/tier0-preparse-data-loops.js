function check(actual, expected) {
    if (actual !== expected) throw new Error(String(actual) + ' !== ' + String(expected));
}
var outside = 11;
function C(value) { this.value = value || 3; }
C.member = C;
function construct(value) {
    return [new C(value).value, new C.member(value).value, (new C).value].join(',');
}
check(construct(7), '7,7,3');
check(construct(9), '9,9,3');
function objects(value) {
    const key = 'computed';
    const object = {value, ...{extra: 2}, [key]: value + 1, 'quoted': outside, 42: 6, __proto__: null};
    return [Object.keys(object).join(','), object.computed, object.quoted, Object.getPrototypeOf(object)].join(';');
}
check(objects(5), '42,value,extra,computed,quoted;6;11;');
check(objects(8), '42,value,extra,computed,quoted;9;11;');
function loops(values) {
    var total = 0;
    for (const value of values) { const doubled = value * 2; total += doubled; }
    for (let i = 0; i < values.length; i++) total += values[i];
    for (const key in {a: 4, b: 5}) total += key.length;
    if (total >= 10) { let increment = outside; total += increment; }
    return total >> 1;
}
check(loops([1, 2, 3]), 15);
check(loops([2, 3]), 14);
var hidden = 13;
function freeAfterBlock(flag) { if (flag) { let hidden = 3; hidden++; } return hidden; }
check(freeAfterBlock(true), 13);
check(freeAfterBlock(false), 13);
function captures(values) {
    const result = [];
    for (let value of values) result.push(() => ++value);
    return result;
}
var closures = captures([3, 8]);
check(closures[0](), 4);
check(closures[1](), 9);
check(closures[0](), 5);
function contextual() { return new.target; }
check(contextual(), undefined);
check(new contextual(), contextual);
var maybeEval = globalThis.eval;
if (typeof maybeEval === 'function') {
    for (const source of [
        'function f() { return {__proto__: null, __proto__: null}; }',
        'function f() { return new C(,...values); }',
        'function f() { return call(,...values); }',
        'function f() { for (async of values) {} }',
        'function f() { for (let x of values) { var x; } }'
    ]) {
        var rejected = false;
        try { maybeEval(source); } catch (error) { rejected = error instanceof SyntaxError; }
        check(rejected, true);
    }
}
function switches(value) {
    switch (value) {
        case 1: const local = outside; value += local; break;
        case 2: value++; // fall through
        default: value += 4;
    }
    return value;
}
check(switches(1), 12);
check(switches(2), 7);
check(switches(0), 4);
print('data-loops-ok');
