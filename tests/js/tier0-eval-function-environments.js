// Parentheses retain a direct eval reference; the guard skips unavailable module eval.
if (typeof globalThis.eval === 'function') {
    var evalSyntaxChecks = 0;
    function evalSyntaxError(callback) {
        evalSyntaxChecks++;
        try { callback(); } catch (error) {
            if (error instanceof SyntaxError) return;
            throw new Error('expected eval SyntaxError at ' + evalSyntaxChecks + ', got ' + error.name + ': ' + error.message);
        }
        throw new Error('expected eval SyntaxError at ' + evalSyntaxChecks);
    }
    evalSyntaxError(() => { let lexical; (eval)('var lexical;'); });
    var evalParameterCalls = 0;
    var evalParameterArrow = (parameter = (eval)('var parameter = 42')) => { evalParameterCalls++; };
    evalSyntaxError(function () { evalParameterArrow(); });
    if (evalParameterCalls !== 0) throw new Error('parameter conflict reached body');

    evalSyntaxError(() => (eval)('new.target'));
    function ordinaryLexicalEval() { let local; (eval)('var local;'); }
    evalSyntaxError(ordinaryLexicalEval);
    function defaultLexicalEval(parameter = 1) { let local; (eval)('var local;'); }
    evalSyntaxError(defaultLexicalEval);
    function capturedLexicalEval(parameter = 3) {
        var parameter;
        let local = parameter;
        var read = (eval)('() => local');
        local = 9;
        return read;
    }
    if (capturedLexicalEval()() !== 9) throw new Error('eval lost lexical alias');
    var originalGlobalArguments = globalThis.arguments;
    var parameterArgumentArrow = (parameter = (eval)('var arguments = "parameter"'), read = () => arguments) => {
        let arguments = 'body';
        if (arguments !== 'body' || read() !== 'parameter') throw new Error('arrow eval argument scopes');
    };
    parameterArgumentArrow();
    if (globalThis.arguments !== originalGlobalArguments) throw new Error('arrow eval changed global arguments');
}
