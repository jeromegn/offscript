// The module tier sees the empty literal through a cached binding.
// Calls before initialization and ordinary conversions must still happen.
function check(actual, expected) {
    if (actual !== expected) throw Error(JSON.stringify([actual, expected]));
}
function addEmpty(value) { return value + empty; }
function matchesEmpty(value) {
    if (value === empty) return "empty";
    return "other";
}
let uninitialized = 0;
for (const fn of [addEmpty, matchesEmpty]) {
    try { fn("before"); }
    catch (e) { if (e instanceof ReferenceError) uninitialized++; }
}
check(uninitialized, 2);
const empty = "";

const flat = "anything".slice(4, 4);
for (const x of ["", flat, "text", "λ", "x".repeat(800), 42, 0, 420n, false, true, null, undefined]) {
    check(addEmpty(x), String(x));
    check(matchesEmpty(x), typeof x === "string" && !x.length ? "empty" : "other");
}

let order = "";
const left = {
    [Symbol.toPrimitive](hint) {
        order += "left:" + hint + ".";
        return "value";
    }
};
check(matchesEmpty(left), "other");
check(matchesEmpty(new String("")), "other");
check(order, "");
check(addEmpty(left), "value");
check(order, "left:default.");

let failed = false;
try { addEmpty(Symbol()); }
catch (e) { failed = e instanceof TypeError; }
check(failed, true);

let changing = "";
function addChanging(value) { return value + changing; }
check(addChanging(2), "2");
changing = 40;
check(addChanging(2), 42);
changing = { [Symbol.toPrimitive](hint) { order += "right:" + hint + "."; return "!"; } };
check(addChanging(left), "value!");
check(order, "left:default.left:default.right:default.");

// String conversion of a delayed suffix precedes the body operation.
function wrapped(value, body) {
    const suffix = "[" + value + "]";
    return "prefix" + body + suffix;
}
order = "";
check(wrapped(left, changing), "prefix![value]");
check(order, "left:default.right:default.");
check(wrapped("é", "λ"), "prefixλ[é]");
console.log("linked empty strings passed");
