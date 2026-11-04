function check(value, message) { if (!value) throw new Error(message); }
function sum(a, b) { var left = a; return left + b; }
function invoke(f, x) { return f(x); }
function invokeMethod(o, x) { return o.method(x); }
function throwValue(x) { throw x; }
function nativeThrow(x) { if (x) throw x; return 17; }
function factory(start) {
    var captured = start;
    return function (step) { captured = captured + step; return captured; };
}
function lexicalFactory(start) {
    let captured = start;
    return function (step) { captured = captured + step; return captured; };
}
function strictReceiver() { 'use strict'; return this; }
function sloppyReceiver() { return this; }
function hoistedParameter(a) { var a; return a; }
function hoistedLocal() { var before = after; var after = 12; return before; }
function missingParameter(a, b) { return b; }
function earlyReturn(a) { return a; var unreachable = 99; }
function eagerArguments(a) { arguments[0] = 81; return a; }
var token = { kind: 'token' };
var object = { base: 8, method: function (x) { return this.base + x; } };
var captured = factory(3), other = factory(100), lexical = lexicalFactory(20);
var identity = captured;
for (var i = 0; i < 8; i++) {
    check(sum(i, 5) === i + 5, 'registers and arithmetic');
    check(invoke(sum, 4) !== invoke(sum, 4), 'missing second argument gives NaN');
    check(invokeMethod(object, i) === i + 8, 'method receiver');
    check(invoke(nativeThrow, 0) === 17, 'interpreted caller to compiled callee');
    var seen = false;
    try { invoke(nativeThrow, token); } catch (e) { seen = e === token; }
    check(seen, 'compiled exception through interpreter');
    seen = false;
    try { throwValue(token); } catch (e) { seen = e === token; }
    check(seen, 'interpreter exception to compiled catch');
    check(captured(1) === i + 4 && other(2) === 102 + i * 2, 'independent shared scopes');
    check(lexical(1) === i + 21, 'lexical shared scope');
    check(captured === identity && captured.extra === undefined, 'healing identity');
    check(strictReceiver.call(token) === token, 'strict receiver');
    check(strictReceiver() === undefined, 'missing strict receiver');
    check(sloppyReceiver.call(null) === globalThis, 'sloppy receiver');
    check(hoistedParameter(11) === 11 && hoistedLocal() === undefined, 'var hoisting');
    check(missingParameter(1) === undefined && earlyReturn(token) === token, 'return and missing parameter');
    check(eagerArguments(1) === 81, 'arguments falls back eagerly');
}
function constFactory() { const fixed = token; return function (value) { fixed = value; }; }
var writeConst = constFactory();
for (var k = 0; k < 3; k++) {
    var constantError = false;
    try { writeConst(10); } catch (e) { constantError = e instanceof TypeError; }
    check(constantError, 'shared const write');
}
check(captured.toString() === 'function (step) { captured = captured + step; return captured; }', 'source reflection');
var later = factory(500);
check(later(1) === 501 && later(1) === 502, 'new closure after descriptor installation');
// The outer binding must remain a Scope root while a callback allocates and
// reenters this interpreter. Both the saved register and accumulator are live.
function holdAcrossCall(value, callback) { return value === callback(value); }
function allocate(value) { for (var j = 0; j < 5000; j++) ({ value: j }); return value; }
check(holdAcrossCall(token, allocate), 'GC across tier boundary');
// A nested call reuses temporary registers. Unused scalar slots must still be
// undefined when the outer callee reads its formal parameters.
function nestedKeys(value) { return Object.keys(value).join(); }
for (var n = 0; n < 3; n++) check(nestedKeys({value: undefined, done: true}) === 'value,done', 'unused scalar slots');
function assignInitiallyMissing(rhs) { 'use strict'; tier0InitiallyMissing = rhs(); }
var referenceError = false;
try { assignInitiallyMissing(function () { globalThis.tier0InitiallyMissing = 3; return 4; }); }
catch (error) { referenceError = error instanceof ReferenceError; }
check(referenceError && tier0InitiallyMissing === 3, 'reference resolved before RHS');
delete globalThis.tier0InitiallyMissing;
print('tier0 boundaries ok');
