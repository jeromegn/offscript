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
}
