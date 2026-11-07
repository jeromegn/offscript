// Dynamic compilation is absent from ordinary whole-module regression runs.
if (typeof globalThis.eval === 'function' && typeof globalThis.Function === 'function') {
    function callableEvalCheck(actual, expected) {
        if (actual !== expected) throw new Error(actual + ' !== ' + expected);
    }
    var callableIndirect = globalThis.eval;
    var callableSource = 'let leafHidden = 7; function leafRead(x) { leafHidden += x; return leafHidden; } leafRead';
    var callableFirst = callableIndirect(callableSource);
    for (var i = 1; i <= 6; i++) callableEvalCheck(callableFirst(i), 7 + i * (i + 1) / 2);
    callableEvalCheck(typeof leafHidden, 'undefined');
    callableEvalCheck(callableFirst.toString(), 'function leafRead(x) { leafHidden += x; return leafHidden; }');
    var callableSecond = callableIndirect(callableSource);
    callableEvalCheck(callableFirst === callableSecond, false);
    callableEvalCheck(callableSecond(1), 8);
    callableEvalCheck(callableFirst(0), 28);
    callableEvalCheck(delete globalThis.leafRead, true);

    var callableBlock = callableIndirect('if (true) { function blockLeaf(v) { return v + 2; } } blockLeaf');
    for (var i = 0; i < 6; i++) callableEvalCheck(callableBlock(i), i + 2);
    callableEvalCheck(delete globalThis.blockLeaf, true);
    var callableConditional = callableIndirect('if (true) function conditionalLeaf(v) { return v + 3; } conditionalLeaf');
    for (var i = 0; i < 6; i++) callableEvalCheck(callableConditional(i), i + 3);
    callableEvalCheck(delete globalThis.conditionalLeaf, true);

    var callableStrict = callableIndirect('"use strict"; var secret = 23; (function readSecret() { return secret; })');
    for (var i = 0; i < 6; i++) callableEvalCheck(callableStrict(), 23);
    callableEvalCheck(typeof secret, 'undefined');
    var callableRecursive = callableIndirect('let origin = 4; (function recur(n) { return n ? recur(n - 1) + 1 : origin; })');
    for (var i = 0; i < 6; i++) callableEvalCheck(callableRecursive(i), i + 4);
    var callableUnicode = callableIndirect('let café = 9; (function κόσμος(x) { return café + x; })');
    for (var i = 0; i < 6; i++) callableEvalCheck(callableUnicode(i), 9 + i);
    callableEvalCheck(callableUnicode.name, 'κόσμος');

    var callableCaller = new Function('x', `
        let state = x;
        let saved = eval('(function read(delta) { state += delta; return state; })');
        for (let k = 0; k < 6; k++) if (saved(1) !== x + k + 1) throw new Error('caller capture');
        return saved;
    `);
    var callableSaved = callableCaller(10);
    callableEvalCheck(callableSaved(2), 18);
    callableEvalCheck(callableSaved(3), 21);
    var callableStrictCaller = new Function('x', `
        'use strict';
        return eval('(function strictRead() { return x; })');
    `);
    var callableSavedStrict = callableStrictCaller(17);
    for (var i = 0; i < 6; i++) callableEvalCheck(callableSavedStrict(), 17);
    var callableWith = new Function("with ({local: 41}) { return eval('(function readWith() { return local; })'); }")();
    for (var i = 0; i < 6; i++) callableEvalCheck(callableWith(), 41);
    var callableProperty = callableIndirect('({method: function property(v) { return v + 1; }}).method');
    for (var i = 0; i < 6; i++) callableEvalCheck(callableProperty(i), i + 1);
    var callableDefault = callableIndirect('let outerDefault = 19; (function defaults(value = outerDefault) { return value; })');
    for (var i = 0; i < 6; i++) callableEvalCheck(callableDefault(), 19);
    var callableMapped = callableIndirect('(function mapped(x) { arguments[0] += 2; return x; })');
    for (var i = 0; i < 6; i++) callableEvalCheck(callableMapped(i), i + 2);
    var callableTarget = callableIndirect('(function target() { return new.target; })');
    for (var i = 0; i < 6; i++) {
        callableEvalCheck(callableTarget(), undefined);
        callableEvalCheck(new callableTarget(), callableTarget);
    }
    var callableThrow = callableIndirect('(function fail(x) { throw x; })');
    for (var i = 0; i < 6; i++) {
        try { callableThrow(i); throw new Error('missing throw'); }
        catch (error) { callableEvalCheck(error, i); }
    }
    // Helper-dependent syntax continues through the general outliner.
    var callableFactory = callableIndirect('(function factory(x) { return function child(y) { return x + y; }; })');
    var callableChild = callableFactory(8);
    for (var i = 0; i < 6; i++) callableEvalCheck(callableChild(i), 8 + i);
    var callablePattern = callableIndirect('(function pattern({value}) { return value; })');
    for (var i = 0; i < 6; i++) callableEvalCheck(callablePattern({value: i}), i);
    var callableRegexp = callableIndirect('(function regexp(text) { return /abc/.test(text); })');
    for (var i = 0; i < 6; i++) callableEvalCheck(callableRegexp('abc'), true);
}
print('oxc tiered callable eval ok');
