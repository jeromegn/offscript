var checks = 0;
function eq(actual, expected) {
    checks++;
    if (expected !== expected) {
        if (actual === actual) throw new Error("Expected NaN");
    } else if (actual !== expected) {
        throw new Error("Check " + checks + ": expected " + expected + ", got " + actual);
    }
}
function fails(fn) {
    var caught = false;
    try { fn(); } catch (e) { caught = true; }
    eq(caught, true);
}

eq(2 + 3, 5); eq(2 - 3, -1); eq(2 * 3, 6); eq(3 / 2, 1.5);
eq(0 / 0, NaN); eq((1 / 0) - (1 / 0), NaN);
eq(1 / ((-0) * 2), -1 / 0); eq(1 / ((-0) / 2), -1 / 0);
eq(1 / ((-0) - 0), -1 / 0); eq(1 / ((-0) + (-0)), -1 / 0);
eq("2" + 3, "23"); eq("7" - 2, 5); eq("3" * 2, 6); eq("9" / 2, 4.5);
eq(true + 2, 3); eq(null + 2, 2); eq(undefined + 2, NaN);
eq(false * 4, 0); eq(null / 2, 0); eq(undefined - 1, NaN);
eq(NaN < 0, false); eq(NaN > 0, false);
eq(NaN <= 0, false); eq(NaN >= 0, false);
eq(0 <= NaN, false); eq(0 >= NaN, false);
eq(undefined <= 0, false); eq("not-a-number" >= 0, false);
eq(1 / 0 <= 1 / 0, true); eq(-1 / 0 < 1 / 0, true);
eq(-0 < 0, false); eq(-0 <= 0, true); eq(0 >= -0, true);
eq("10" < "2", true); eq("ab" <= "ab", true);

var trace = "";
function operand(name, value) {
    var object = {};
    Object.defineProperty(object, Symbol.toPrimitive, {
        get: function () {
            trace += "get" + name + ";";
            return function (hint) {
                eq(this, object);
                trace += name + ":" + hint + ";";
                return value;
            };
        }
    });
    return object;
}
var left = operand("L", 8), right = operand("R", 2);
function lhs() { trace += "evalL;"; return left; }
function rhs() { trace += "evalR;"; return right; }
eq(lhs() + rhs(), 10);
eq(trace, "evalL;evalR;getL;L:default;getR;R:default;");
trace = ""; eq(left - right, 6); eq(trace, "getL;L:number;getR;R:number;");
trace = ""; eq(left * right, 16); eq(trace, "getL;L:number;getR;R:number;");
trace = ""; eq(left / right, 4); eq(trace, "getL;L:number;getR;R:number;");
trace = ""; eq(left < right, false); eq(trace, "getL;L:number;getR;R:number;");
trace = ""; eq(left > right, true); eq(trace, "getL;L:number;getR;R:number;");
trace = ""; eq(left <= right, false); eq(trace, "getL;L:number;getR;R:number;");
trace = ""; eq(left >= right, true); eq(trace, "getL;L:number;getR;R:number;");

trace = "";
var ordinary = {
    valueOf: function () { trace += "valueOf;"; return {}; },
    toString: function () { trace += "toString;"; return "7"; }
};
eq(ordinary - 2, 5); eq(trace, "valueOf;toString;");
var absentHook = { valueOf: function () { return 7; } };
absentHook[Symbol.toPrimitive] = null;
eq(absentHook + 1, 8);

var badResult = {};
badResult[Symbol.toPrimitive] = function () { return {}; };
fails(function () { return badResult + 1; });
var notCallable = {};
notCallable[Symbol.toPrimitive] = 3;
fails(function () { return notCallable * 2; });
var throwing = {};
Object.defineProperty(throwing, Symbol.toPrimitive, {
    get: function () { trace += "throw;"; throw new Error("coercion failed"); }
});
trace = "";
fails(function () { return throwing + right; });
eq(trace, "throw;");
fails(function () { return Symbol("number") + 1; });
var unordered = { valueOf: function () { return NaN; } };
eq(unordered < 0, false); eq(unordered > 0, false);
eq(unordered <= 0, false); eq(unordered >= 0, false);

// Primitive arithmetic must not read coercion hooks on the prototypes.
Object.defineProperty(Number.prototype, Symbol.toPrimitive, {
    get: function () { throw new Error("Primitive number hook read"); }
});
Object.defineProperty(String.prototype, Symbol.toPrimitive, {
    get: function () { throw new Error("Primitive string hook read"); }
});
eq(4 + 5, 9); eq(4 - 5, -1); eq(4 * 5, 20); eq(4 / 5, 0.8);
eq("a" + 2, "a2"); eq("4" - 1, 3);
eq(2 < 3, true); eq(3 >= 2, true);
print("coercions ok");
