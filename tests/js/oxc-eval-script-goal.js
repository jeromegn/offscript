// Both eval frontends keep Script grammar after removing Boa's Module goal.
if (typeof globalThis.eval === 'function') {
    var scriptGoalIndirect = globalThis.eval;
    // Whole-module artifacts cannot lower direct eval, even in a guarded body.
    var scriptGoalDirect = new Function("source", "return eval(source);");
    function scriptGoalCheck(actual, expected) {
        if (actual !== expected) throw new Error(String(actual) + ' != ' + String(expected));
    }
    var scriptGoalSources = [
        'function f() {} import.meta',
        'function f() {} import value from "missing"',
        'function f() {} export { f }',
        'function f() {} export default 1',
        'function f() {} await 1'
    ];
    for (var scriptGoalIndex = 0; scriptGoalIndex < scriptGoalSources.length; scriptGoalIndex++) {
        var scriptGoalSource = scriptGoalSources[scriptGoalIndex];
        try { scriptGoalIndirect(scriptGoalSource); throw new Error('indirect accepted module syntax'); }
        catch (error) { scriptGoalCheck(error.name, 'SyntaxError'); }
        try { scriptGoalDirect(scriptGoalSource); throw new Error('direct accepted module syntax'); }
        catch (error) { scriptGoalCheck(error.name, 'SyntaxError'); }
    }
    // Sloppy Script permits await as an identifier and Annex B HTML comments.
    var scriptGoalValid = 'function f() { var await = 17; return await; }\n<!-- open\n--> close\nf()';
    scriptGoalCheck(scriptGoalIndirect(scriptGoalValid), 17);
    scriptGoalCheck(scriptGoalDirect(scriptGoalValid), 17);
    scriptGoalCheck(scriptGoalIndirect('"use strict"; function f() { return 19; } f()'), 19);
    scriptGoalCheck(scriptGoalDirect('"use strict"; function f() { return 19; } f()'), 19);
}
print('eval script goal ok');
