var labelEval = globalThis.eval;
if (typeof labelEval === 'function') {
    var labelSources = ['let: 42;', 'l\\u0065t: 42;', 'if (1) l\\u0065t: 42;', 'static: 42;', 'st\\u0061tic: 42;'];
    for (var labelIndex = 0; labelIndex < labelSources.length; labelIndex++) {
        Function(labelSources[labelIndex])();
        labelEval(labelSources[labelIndex]);
        var strictLabelRejected = false;
        try { Function("'use strict'; " + labelSources[labelIndex]); }
        catch (labelError) { strictLabelRejected = labelError instanceof SyntaxError; }
        if (!strictLabelRejected) throw new Error('strict reserved label accepted');
    }
    var letFunctionForms = ['function let() {}', 'async function let() {}', 'function* let() {}', 'async function* let() {}'];
    for (var letFunctionIndex = 0; letFunctionIndex < letFunctionForms.length; letFunctionIndex++) {
        var letFunction = labelEval('(' + letFunctionForms[letFunctionIndex] + ')');
        if (letFunction.name !== 'let') throw new Error('sloppy function name');
        var strictLetFunctionRejected = false;
        try { labelEval("'use strict'; (" + letFunctionForms[letFunctionIndex] + ')'); }
        catch (functionNameError) { strictLetFunctionRejected = functionNameError instanceof SyntaxError; }
        if (!strictLetFunctionRejected) throw new Error('strict let function accepted');
    }
}
