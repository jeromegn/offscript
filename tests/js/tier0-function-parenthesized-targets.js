var parenthesizedTargetEval = globalThis.eval;
if (typeof parenthesizedTargetEval === 'function') {
    var parenthesizedTargetFunction = Function('var a, b; [(a), b] = [1, 2]; return a + b;');
    var parenthesizedSuperFunction = Function("var obj = { __proto__: { set man(value) { this.stored = value; } }, test() { var b; [(super.man), b] = [1, 2]; return b; } }; return obj.test() + obj.stored;");
    if (parenthesizedSuperFunction() !== 3) throw new Error('parenthesized super target');
    if (parenthesizedTargetFunction() !== 3) throw new Error('parenthesized assignment target');
}
