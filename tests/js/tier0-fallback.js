function check(value, message) { if (!value) throw new Error(message); }
function optional(x) { return x?.value; }
function defaults(a = 4) { return a; }
function destructure({x}) { return x; }
function nested(a) { return function () { return a; }; }
function control(x) { if (x) return 1; return 2; }
function duplicate(a, a) { return a; }
function namedExpression() { var f = function self() { return self; }; return f() === f; }
function strings() { return 'unsupported literal'; }
function parentheses(o) { return (o.method)(); }
var object = { method: function () { return this; } };
for (var i = 0; i < 4; i++) {
    check(optional({value: 3}) === 3 && defaults() === 4, 'new syntax');
    check(destructure({x: 8}) === 8 && nested(9)() === 9, 'nested scopes');
    check(control(0) === 2 && duplicate(1, 2) === 2, 'control and duplicate parameters');
    check(namedExpression(), 'self binding');
    check(strings() === 'unsupported literal', 'literal fallback');
    check(parentheses(object) === object, 'parenthesized method receiver');
}
print('tier0 fallback ok');
