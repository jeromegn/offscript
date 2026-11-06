function check(value, expected) {
    if (value !== expected) throw new Error(String(value) + ' !== ' + String(expected));
}
function outer(initial) {
    let capturedOnlyByColdBody = initial;
    return function cold(delta) {
        'use strict';
        // Preserve source and the binding that only this deferred body reads.
        capturedOnlyByColdBody += delta;
        return capturedOnlyByColdBody;
    };
}
var a = outer(10), b = outer(20);
check(a(1), 11);
check(a(2), 13);
check(b(3), 23);
check(a.toString().indexOf('capturedOnlyByColdBody += delta;') >= 0, true);
function mapped(x) { arguments[0] = 8; return x; }
function unmapped(x) { 'use strict'; arguments[0] = 8; return x; }
check(mapped(2), 8);
check(unmapped(2), 2);
var arrow = (x) => { const y = x + 1; return y; };
check(arrow(4), 5);
check(arrow.toString().indexOf('const y = x + 1;') >= 0, true);
function withDefault(x = 7) { return x + 1; }
check(withDefault(), 8);
check(withDefault.length, 0);
function decimalConstant() { return 42; }
function noValue() { return; }
function asiValue() { return 9 }
function newlineReturn() { return
  9;
}
var constantText = function () { return 'λ'; };
check(decimalConstant(), 42);
check(noValue(), undefined);
check(asiValue(), 9);
check(newlineReturn(), undefined);
check(constantText(), 'λ');
check(constantText.toString().indexOf("return 'λ';") >= 0, true);
var keyCalls = 0;
function nextKey() { keyCalls++; return 'value'; }
var keyed = { [nextKey()]: function () { return 77; } };
check(keyCalls, 1);
check(keyed.value(), 77);
check(keyed.value.name, 'value');
check(keyed.value.toString().indexOf('return 77;') >= 0, true);
var preparseEval = globalThis.eval;
if (typeof preparseEval === 'function') {
    var rejected = false;
    try { preparseEval('function coldNeverCalled() { let duplicate; let duplicate; }'); }
    catch (error) { rejected = error instanceof SyntaxError; }
    check(rejected, true);
    rejected = false;
    try { preparseEval('function coldNeverCalled(a, a) { "use strict"; }'); }
    catch (error) { rejected = error instanceof SyntaxError; }
    check(rejected, true);
    rejected = false;
    try { preparseEval('"use strict"; function neverCalled() { return 010; }'); }
    catch (error) { rejected = error instanceof SyntaxError; }
    check(rejected, true);
    rejected = false;
    try { preparseEval('function neverCalled() { return 1 2; }'); }
    catch (error) { rejected = error instanceof SyntaxError; }
    check(rejected, true);
}
print('preparse compact ok');
