function mustThrowOptionalTypeError(callback) {
    try { callback(); } catch (error) {
        if (error instanceof TypeError) return;
        throw error;
    }
    throw new Error('mandatory optional-chain link did not throw');
}
var optionalNullChild = {child: null};
mustThrowOptionalTypeError(function () { optionalNullChild?.child.value; });
var optionalExpressions = 0, optionalCoercions = 0;
function optionalKey() {
    optionalExpressions++;
    return {toString: function () { optionalCoercions++; return 'value'; }};
}
mustThrowOptionalTypeError(function () { optionalNullChild?.child[optionalKey()]; });
if (optionalExpressions !== 1 || optionalCoercions !== 0) throw new Error('key evaluation order');
var optionalCallArguments = 0;
mustThrowOptionalTypeError(function () { optionalNullChild?.child.method(optionalCallArguments++); });
if (optionalCallArguments !== 0) throw new Error('mandatory member must precede call arguments');
mustThrowOptionalTypeError(function () { delete optionalNullChild?.child.value; });
var optionalNullRoot = null;
if (optionalNullRoot?.child.value !== undefined) throw new Error('chain did not short circuit');
mustThrowOptionalTypeError(function () { (optionalNullRoot?.child).value; });
