var parenthesizedTargetEval = globalThis.eval;
if (typeof parenthesizedTargetEval === 'function') {
    // No-return bodies exercise the native shell parser as well as bytecode.
    Function('var a, b; [(a), b] = [1, 2];');
    Function('var a, b; ({ a: (a), b } = { a: 1, b: 2 });');
    var parenthesizedTargetFunction = Function('var a, b; [(a), b] = [1, 2]; return a + b;');
    var parenthesizedObjectFunction = Function('var a, b; ({ a: (a), b } = { a: 1, b: 2 }); return a + b;');
    if (parenthesizedObjectFunction() !== 3) throw new Error('parenthesized object target');
    var parenthesizedDefaultFunction = Function('var a, b; ({ a: (a) = 5, b } = { b: 2 }); return a + b;');
    if (parenthesizedDefaultFunction() !== 7) throw new Error('parenthesized object default');
    var invalidParenthesizedDefault = false;
    try { Function('var a; ({ a: (a = 5) } = {});'); }
    catch (targetError) { invalidParenthesizedDefault = targetError instanceof SyntaxError; }
    if (!invalidParenthesizedDefault) throw new Error('parenthesized default accepted');
    var parenthesizedSuperFunction = Function("var obj = { __proto__: { set man(value) { this.stored = value; } }, test() { var b; [(super.man), b] = [1, 2]; return b; } }; return obj.test() + obj.stored;");
    if (parenthesizedSuperFunction() !== 3) throw new Error('parenthesized super target');
    if (parenthesizedTargetFunction() !== 3) throw new Error('parenthesized assignment target');
}
