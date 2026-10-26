function eq(actual, expected) {
    if (expected !== expected) {
        if (actual === actual) throw new Error("Expected NaN");
    } else if (actual !== expected) {
        throw new Error("Expected " + expected + ", got " + actual);
    }
}
function chain(a, b, c) { return (a + b + c) * 2; }
function tree(a, b, c, d) { return (a + b) + (c + d); }
function arithmetic(a, b, c, d) { return (a + b) * (c + d) - (a + b) / (c + d); }
function subtract(a, b, c, d) { return (a + b) - (c + d); }
function constantLeft(a, b) { return 2 * (a + b); }
function constantRight(a, b) { return (a + b) * 2; }
function bothKnown(a, b) { return (a + 1) + (2 + b); }
function compare(a, b, c, d) {
    return [(a + b) < (c + d), (a + b) <= (c + d),
            (a + b) > (c + d), (a + b) >= (c + d),
            (a + b) === (c + d), (a + b) !== (c + d)];
}
function comparisons(actual, expected) {
    for (var i = 0; i < 6; i++) eq(actual[i], expected[i]);
}
eq(chain(1, 2, 3), 12); eq(chain("1", 2, 3), 246);
eq(chain(1, "2", 3), 246); eq(chain(1, 2, "3"), 66);
eq(tree(1, 2, 3, 4), 10); eq(tree("1", 2, 3, 4), "127");
eq(tree(1, 2, "3", 4), "334"); eq(tree("1", 2, "3", 4), "1234");
eq(tree("", "", "", ""), ""); eq(bothKnown(3, 4), 10);
eq(bothKnown("3", "4"), "3124");
eq(arithmetic(1, 2, 1, 1), 4.5); eq(arithmetic("1", "2", "0", "2"), 18);
eq(subtract("1", "2", 1, 1), 10);
eq(constantLeft("1", 2), 24); eq(constantRight(1, "2"), 24);
eq(chain(undefined, 2, 3), 0 / 0); eq(chain(null, false, true), 2);
eq(chain(true, 2, 3), 12); eq(tree(undefined, "x", 1, 2), "undefinedx3");
var negativeZero = -1 / (1 / 0);
eq(1 / tree(negativeZero, negativeZero, negativeZero, negativeZero), -1 / 0);
eq(chain(1 / 0, -1 / 0, 2), 0 / 0);
eq(tree(9007199254740992, 1, -9007199254740992, 0), 0);
comparisons(compare(1, 2, 3, 4), [true, true, false, false, false, true]);
comparisons(compare("1", "0", "2", ""), [true, true, false, false, false, true]);
comparisons(compare("1", "0", 2, 0), [false, false, true, true, false, true]);
comparisons(compare("1", "0", 5, 5), [false, true, false, true, false, true]);
comparisons(compare(negativeZero, negativeZero, 0, 0), [false, true, false, true, true, false]);
comparisons(compare(undefined, 0, 0, 0), [false, false, false, false, false, true]);

var trace = "";
function operand(name, value) {
    trace += "e" + name + ";";
    var object = {};
    Object.defineProperty(object, Symbol.toPrimitive, {
        get: function () {
            trace += "g" + name + ";";
            return function(hint) { trace += name + ":" + hint + ";"; return value; };
        }
    });
    return object;
}
function orderLeft() { return (operand("a", 1) + operand("b", 2) + operand("c", 3)) * 2; }
function orderRight() { return (operand("a", 1) + (operand("b", 2) + operand("c", 3))) * 2; }
function orderTree() { return (operand("a", 1) + operand("b", "2")) * (operand("c", "3") + operand("d", 4)); }
eq(orderLeft(), 12);
eq(trace, "ea;eb;ga;a:default;gb;b:default;ec;gc;c:default;");
trace = ""; eq(orderRight(), 12);
eq(trace, "ea;eb;ec;gb;b:default;gc;c:default;ga;a:default;");
trace = ""; eq(orderTree(), 408);
eq(trace, "ea;eb;ga;a:default;gb;b:default;ec;ed;gc;c:default;gd;d:default;");

// Coercion of the first sum must precede later operand evaluation.
var shared = 1;
function mutation() {
    return (shared + { valueOf: function() { shared = 10; return 2; } } + shared) * 2;
}
eq(mutation(), 26); eq(shared, 10);
function later() { trace += "later;"; return 2; }
var throwing = { valueOf: function() { trace += "throw;"; throw 73; } };
function firstThrow() { return (throwing + 1 + later()) * 2; }
function rightThrow() { return 1 + (throwing + 1) * later(); }
trace = "";
try { firstThrow(); throw new Error("missing exception"); } catch(e) { eq(e, 73); }
eq(trace, "throw;");
trace = "";
try { rightThrow(); throw new Error("missing exception"); } catch(e) { eq(e, 73); }
eq(trace, "throw;");
function symbolThrow() { return (Symbol("x") + 1) * later(); }
trace = "";
var caught = false;
try { symbolThrow(); } catch(e) { caught = true; }
eq(caught, true); eq(trace, "");

// Values crossing a generic call/store still use the original boxed ABI.
function identity(x) { return x; }
function escape(a, b, c) { var value = a + b + c; return [value, identity(value), value + "!"]; }
var numeric = escape(1, 2, 3), string = escape("1", 2, 3);
eq(numeric[0], 6); eq(numeric[1], 6); eq(numeric[2], "6!");
eq(string[0], "123"); eq(string[1], "123"); eq(string[2], "123!");
print("addition pairs ok");
