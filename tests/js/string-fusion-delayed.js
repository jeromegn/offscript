function eq(actual, expected) {
    if (actual !== expected) throw Error(JSON.stringify([actual, expected]));
}

let events = "";
function wrapped(value, body, kind) {
    const suffix = "[" + value + "]";
    events += "!";
    value = "replaced";
    return kind === 1 ? [suffix] : kind === 2 ? suffix : "prefix" + body + suffix;
}

function observable(label, text) {
    return { [Symbol.toPrimitive](hint) { events += label + hint; return text; } };
}

eq(wrapped(observable("a", "η"), observable("b", "é"), 0), "prefixé[η]");
eq(events, "adefault!bdefault");
eq(wrapped("last", 0, 1)[0], "[last]");
eq(wrapped("other", 0, 2), "[other]");
events = "";
try {
    wrapped(Symbol("invalid"), observable("bad", ""), 1);
    throw Error("expected an exception");
} catch (e) {
    eq(e instanceof TypeError, true);
}
eq(events, "");

function pair(x, y) {
    const suffix = "((" + x + "))";
    return y + suffix;
}
for (const size of [0, 1, 2, 7, 15, 16, 31, 32, 59, 60, 63, 64, 65, 127, 1000]) {
    const body = "x".repeat(size);
    for (const name of ["", "x", "\x80", "💡", "中", "\ud800", "\udfff", body]) {
        eq(wrapped(name, body, 0), ["prefix", body, "[", name, "]"].join(""));
        eq(pair(name, body), [body, "((", name, "))"].join(""));
    }
}

// The original suffix is shared, changed, captured or read on a backedge.
function general(x, n) {
    let suffix = "[" + x + "]";
    const original = suffix;
    while (n-- > 0) suffix += original;
    return () => "prefix" + suffix;
}
eq(general("tag", 2)(), "prefix[tag][tag][tag]");
// Three trailing pieces may share a flat leaf after a long or rope body.
function endOfRope(head, body, token) {
    const end = "::" + token + "!";
    const left = head + ":";
    return left + body + end;
}
const long = "0123456789".repeat(35);
for (const width of [1, 28, 29, 30, 31, 32, 33, 63, 200]) {
    const token = "abc".repeat(20).slice(3, 3 + width);
    const html = endOfRope("head", long + long, token);
    eq(html, ["head:", long, long, "::", token, "!"].join(""));
    eq(html.slice(-1), "!");
}
console.log("ok");
