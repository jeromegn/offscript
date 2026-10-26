function eq(actual, expected) {
    if (actual !== expected) throw new Error("Expected " + expected + ", got " + actual);
}
function hot() {
    var sum = 0;
    for (var i = 0; i < 20; i++) sum += i * 2;
    return sum;
}
eq(hot(), 380);

// Default undefined, zero-trip loops, and assignments on only some paths.
function early() { var old = x; var x = 12; return old; }
function conditional(flag) { if (flag) { var x = 12; } return x; }
function zeroTrip(n) { for (var i = 0; i < n; i++) { var x = i; } return x; }
function conditionalBreak(flag) {
    var x;
    for (var i = 0; i < 2; i++) {
        if (flag) break;
        x = 10;
    }
    return x;
}
eq(early(), undefined);
eq(conditional(false), undefined); eq(conditional(true), 12);
eq(zeroTrip(0), undefined); eq(zeroTrip(2), 1);
eq(conditionalBreak(true), undefined); eq(conditionalBreak(false), 10);

// Fixed-point propagation must remove dependent locals too.
function changing(flag) {
    var a = 1;
    if (flag) a = "7";
    var b = a, c = b;
    return c + 2;
}
eq(changing(false), 3); eq(changing(true), "72");

// Boxes that escape are immutable values; updates cannot mutate old aliases.
function aliases() {
    var i = 1, a = [i], before = i++;
    function capture() { return before; }
    var after = ++i;
    eq(a[0], 1); eq(capture(), 1); eq(after, 3); eq(i, 3);
    var j = 5, saved = j, result = j--;
    eq(saved, 5); eq(result, 5); eq(j, 4);
}
aliases();

var trace = "";
function operand(n) {
    trace += "e" + n;
    return { valueOf: function() { trace += "v" + n; return n; } };
}
function coercions() {
    var a = operand(3) * operand(4);
    eq(a, 12); eq(trace, "e3e4v3v4");
    trace = "";
    var b = 2 - operand(4);
    eq(b, -2); eq(trace, "e4v4");
    trace = "";
    var c = operand(8) / 2;
    eq(c, 4); eq(trace, "e8v8");
    eq(2 + "3", "23"); eq("3" + 2, "32");
    eq(2 + { valueOf: function() { return "x"; } }, "2x");
    eq({ valueOf: function() { return "x"; } } + 2, "x2");
    eq(2 < operand(4), true);
    eq(operand(4) >= 2, true);
}
coercions();
function throws() { return 2 * { valueOf: function() { throw 73; } }; }
try { throws(); throw new Error("missing exception"); } catch (e) { eq(e, 73); }

function floating() {
    var zero = 0, negativeZero = zero / -1;
    eq(1 / negativeZero, -1 / zero);
    var nan = zero / zero;
    eq(nan === nan, false); eq(nan !== nan, true);
    eq(nan < zero, false); eq(nan <= zero, false);
    eq(zero > nan, false); eq(zero >= nan, false);
    eq(0 === negativeZero, true);
    var large = 9007199254740992;
    large++;
    eq(large, 9007199254740992);
}
floating();

function shift(i) { return (i ^ 3) << 2; }
function bits() {
    var x = 5.75, i = x | 0, j = shift(i);
    eq(i, 5); eq(j, 24); eq(j >> 2, 6); eq(j >>> 1, 12);
    eq(x, 5.75);
}
bits();

function indices() {
    var a = [10, 20, 30], i = 0;
    eq(a[i++], 10); eq(i, 1);
    a[i++] = 40;
    eq(a[1], 40); eq(i, 2);
    a[i] += a[--i];
    eq(a[2], 70); eq(i, 1);
    var b = [];
    b[i] = 8; eq(b[i], 8); eq(b[0], undefined);
    var object = { "1": 5 };
    eq(object[i], 5); object[i] = 9; eq(object[i], 9);
    eq("abc"[i], "b");
    eq(a[-1], undefined); eq(a[0.5], undefined);
    eq(a[20], undefined);
    var fractional = 1.5, aliases = [fractional];
    eq(a.at(fractional), 40);
    eq(fractional, 1.5); eq(aliases[0], 1.5);
}
indices();
print("numeric locals ok");
