if (typeof globalThis.eval === 'function' && typeof globalThis.Function === 'function') {
    var labelledEval = new Function('source', 'return eval(source);');
    function labelledCheck(actual, expected) {
        if (actual !== expected) throw new Error('labelled function: ' + actual + ' !== ' + expected);
    }
    var labelledSources = [
        'f(); outer: inner: function f() { return 7; } f()',
        '{ f(); outer: inner: function f() { return 7; } } f()',
        '{ f(); outer: function f() { return 1; } function f() { return 7; } } f()',
        'switch (1) { case 1: f(); case 2: outer: inner: function f() { return 7; } } f()',
        'eval("f(); outer: inner: function f() { return 7; } f()")',
        'var value; stop: { value = f(); break stop; outer: function f() { return 7; } } value + (typeof f === "undefined" ? 0 : 100)',
        'let f = 3; var value; { value = f(); outer: inner: function f() { return 7; } } value + f - 3'
    ];
    for (var labelledSource of labelledSources) {
        for (var labelledRun = 0; labelledRun < 6; labelledRun++) {
            labelledCheck(labelledEval(labelledSource), 7);
        }
    }
    var labelledFunction = new Function('f(); outer: inner: function f() { return 7; } return f();');
    for (var labelledRun = 0; labelledRun < 6; labelledRun++) labelledCheck(labelledFunction(), 7);
    var labelledDefault = new Function('f = null', 'f(); outer: function f() { return 7; } return f();');
    var labelledArguments = new Function('arguments(); outer: function arguments() { return 7; } return arguments();');
    for (var labelledRun = 0; labelledRun < 6; labelledRun++) {
        labelledCheck(labelledDefault(), 7);
        labelledCheck(labelledArguments(), 7);
    }
    var labelledIndirect = globalThis.eval;
    labelledCheck(labelledIndirect('labelledGlobal(); outer: function labelledGlobal() { return 7; } labelledGlobal()'), 7);
    var labelledDescriptor = Object.getOwnPropertyDescriptor(globalThis, 'labelledGlobal');
    labelledCheck(labelledDescriptor.writable, true);
    labelledCheck(labelledDescriptor.enumerable, true);
    labelledCheck(labelledDescriptor.configurable, true);
    labelledCheck(delete globalThis.labelledGlobal, true);
}
print('annex b labelled functions ok');
