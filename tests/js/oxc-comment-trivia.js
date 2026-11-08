function commentCheck(actual, expected) {
    if (!Object.is(actual, expected)) throw new Error(String(actual) + ' != ' + String(expected));
}
var commentSpace = 17;
commentCheck(commentSpace, 17);
var commentEffects = 0;
function commentEffect() { commentEffects++; return commentEffects; }
/* @__PURE__ */ commentEffect();
/* #__PURE__ */ commentEffect();
/* @__NO_SIDE_EFFECTS__ */ function commentAnnotated() { return commentEffect(); }
commentCheck(commentAnnotated(), 3);
function commentReturn() {
    return /* a newline is still an ASI boundary
    */ 99;
}
commentCheck(commentReturn(), undefined);
var commentIncrement = 1, commentOther = 2;
commentIncrement /* newline must separate postfix operators
*/ ++commentOther;
commentCheck(commentIncrement, 1);
commentCheck(commentOther, 3);
function commentSource() { /* preserved 😀 */ return 'ok'; }
commentCheck(commentSource.toString(), "function commentSource() { /* preserved 😀 */ return 'ok'; }");
for (var commentIteration = 0; commentIteration < 8; commentIteration++) {
    commentCheck(commentSource(), 'ok');
    commentCheck(commentReturn(), undefined);
}
var commentEval = globalThis.eval;
if (typeof commentEval === 'function' && typeof globalThis.Function === 'function') {
    commentCheck(commentEval('1 // comment\n + 2'), 3);
    commentCheck(commentEval('1 /* comment \u2028 */ + 2'), 3);
    commentCheck(commentEval('<!-- legacy line comment\n42'), 42);
    commentCheck(commentEval('42\n--> trailing legacy comment'), 42);
    commentCheck(Function('return /* comment\n*/ 99')(), undefined);
    var commentSyntax = 0;
    try { commentEval('/* unterminated'); } catch (error) { if (error instanceof SyntaxError) commentSyntax++; }
    try { Function('throw /* newline\n*/ 1'); } catch (error) { if (error instanceof SyntaxError) commentSyntax++; }
    commentCheck(commentSyntax, 2);
}
console.log('comment trivia ok');
