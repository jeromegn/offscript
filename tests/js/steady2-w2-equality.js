function checkEquality(a, b, strict, loose, label) {
    if ((a === b) !== strict || (a !== b) === strict ||
        (a == b) !== loose || (a != b) === loose) {
        throw new Error("wrong equality for " + label);
    }
}

var nan = Number("NaN");
var large = Number("536870912");
var object = { valueOf: function () { return 7; } };
var boxed = new Number(7);
var text = ["dynamic", "-text"].join("");
var symbol = Symbol("s");
var big = BigInt("9007199254740993");

for (var i = 0; i < 8; i++) {
    checkEquality(7, 7, true, true, "same small integer");
    checkEquality(-536870912, -536870911, false, false, "distinct small integers");
    checkEquality(large, Number("536870912"), true, true, "separate heap Numbers");
    checkEquality(large, 536870911, false, false, "heap Number and small integer");
    checkEquality(nan, nan, false, false, "same NaN box");
    checkEquality(-0, 0, true, true, "signed zero");
    checkEquality(0, -0, true, true, "signed zero reversed");
    checkEquality(object, object, true, true, "same object");
    checkEquality(object, {}, false, false, "distinct objects");
    checkEquality(object, 7, false, true, "object-to-number conversion");
    checkEquality(boxed, 7, false, true, "Number wrapper");
    checkEquality(boxed, new Number(7), false, false, "distinct Number wrappers");
    checkEquality(text, text, true, true, "same dynamic string");
    checkEquality(text, ["dynamic-", "text"].join(""), true, true, "equal dynamic text");
    checkEquality(text, "dynamic-text", true, true, "dynamic and static text");
    checkEquality("literal", "literal", true, true, "static text");
    checkEquality("literal", "litter!", false, false, "different static text");
    checkEquality(null, null, true, true, "same null");
    checkEquality(undefined, undefined, true, true, "same undefined");
    checkEquality(null, undefined, false, true, "distinct nullish values");
    checkEquality(undefined, null, false, true, "distinct nullish values reversed");
    checkEquality(true, true, true, true, "same boolean");
    checkEquality(true, false, false, false, "distinct booleans");
    checkEquality(false, 0, false, true, "boolean-to-number conversion");
    checkEquality("7", 7, false, true, "string-to-number conversion");
    checkEquality(symbol, symbol, true, true, "same symbol");
    checkEquality(symbol, Symbol("s"), false, false, "distinct symbols");
    checkEquality(big, big, true, true, "same BigInt");
    checkEquality(big, BigInt("9007199254740993"), true, true, "equal BigInt digits");
    checkEquality(big, 9007199254740992, false, false, "rounded Number and BigInt");
    checkEquality(7n, 7, false, true, "small integer and BigInt");
    checkEquality(globalThis, globalThis, true, true, "host global identity");
    checkEquality(globalThis, null, false, false, "ordinary host global and null");
}

// Page hosts can expose the Annex B callable. Generic compiled comparisons
// must preserve its nullish behavior independently of literal special cases.
if (typeof document !== "undefined" && typeof document.createElement === "function") {
    var all = document.all;
    if (all !== undefined) {
        checkEquality(all, all, true, true, "document.all identity");
        checkEquality(all, null, false, true, "document.all and null");
        checkEquality(undefined, all, false, true, "undefined and document.all");
    }
}
