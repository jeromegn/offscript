// A saved prefix, a delayed suffix, and a direct six-piece expression.
function check(actual, expected) {
    if (actual !== expected) throw new Error(JSON.stringify([actual, expected]));
}
function format(tag, name, value, body, split) {
    let head = "#" + tag;
    if (name) head = head + ":" + name + "=>" + value + "!";
    const end = "<<" + tag + "]";
    const start = head + "[";
    if (split) return [start, body, end];
    return start + body + end;
}
function frame(a, b, c) { const p = "" + a; return p + "|" + b + "::" + c + ";"; }
function accent(a, b, c) { const p = "" + a; return p + "|" + b + "éÆ" + c + ";"; }
function wide(a, b, c) { const p = "" + a; return p + "|" + b + "λ💡" + c + ";"; }
function utf16(a, b, c) { const p = "" + a; return p + "|" + b + "正字" + c + ";"; }
function binary(a, b, c) { const p = "" + a; return p + "\0" + b + "\0\0" + c + "\0"; }
const encode = new TextEncoder();
for (const n of [0, 1, 2, 3, 5, 7, 8, 15, 31, 32, 50, 51, 52, 55, 56, 57, 58, 59, 60, 61, 62, 63, 64, 65, 128, 4096]) {
    const view = ("-@" + "X".repeat(n) + "@-").slice(2, -2);
    const tag = n % 2 ? "abc" : "name";
    const name = n % 3 ? "item" : "";
    for (const data of ["", "v", "à", "😃", "\udc00", "\ud800", view]) {
        const expected = ["#", tag, name ? [":", name, "=>", data, "!"].join("") : "", "[", view, "<<", tag, "]"].join("");
        const full = format(tag, name, data, view, false);
        check(full, expected);
        check(format(tag, name, data, view, true).join(""), expected);
        check(encode.encode(full).join(","), encode.encode(expected).join(","));
        const prefix = "#" + tag;
        check(frame(prefix, data, view), [prefix, "|", data, "::", view, ";"].join(""));
        check(binary(prefix, data, view), [prefix, "\0", data, "\0\0", view, "\0"].join(""));
        check(accent(prefix, data, view), [prefix, "|", data, "éÆ", view, ";"].join(""));
        check(utf16(prefix, data, view), [prefix, "|", data, "正字", view, ";"].join(""));
        check(wide(prefix, data, view), [prefix, "|", data, "λ💡", view, ";"].join(""));
        check(prefix, ["#", tag].join(""));
    }
}
const alias = "#" + "a".repeat(2);
const chain = frame(alias, alias, alias);
check(chain, "#aa|#aa::#aa;");
check(frame(chain, chain, chain), [chain, "|", chain, "::", chain, ";"].join(""));
check(alias + "?", "#aa?");
check(chain, "#aa|#aa::#aa;");

let seen = "", other;
function observable(id, text) {
    return { [Symbol.toPrimitive](hint) { seen += id + hint; return text; } };
}
function delayed(head, value, body, cold) {
    const end = "<<" + value + "]";
    const start = head + "[";
    seen += "!";
    head = value = null;
    if (cold) return start + end;
    return start + body + end;
}
check(delayed(observable("p", "base"), observable("s", 12), observable("b", "body"), false), "base[body<<12]");
check(seen, "sdefaultpdefault!bdefault");
seen = "";
check(delayed(observable("p", "base"), observable("s", 12), observable("b", "body"), true), "base[<<12]");
check(seen, "sdefaultpdefault!");
seen = "";
check(frame(observable("p", 1), observable("b", 2), observable("s", 3)), "1|2::3;");
check(seen, "pdefaultbdefaultsdefault");
seen = "";
const prefix = "#" + "xy".repeat(1);
const final = { [Symbol.toPrimitive](hint) { other = prefix + "Q"; seen += hint; return "Ω"; } };
check(frame(prefix, "", final), "#xy|::Ω;");
check(other, "#xyQ");
check(seen, "default");
check(prefix, "#xy");
let caught = false;
try { frame(prefix, "a", Symbol()); } catch (e) { caught = e instanceof TypeError; }
check(caught, true);
check(prefix, "#xy");
// Equal-length literals in different units can have different values at
// the same relative offset. Reuse older closures after instantiating all
// units, including a non-ASCII delimiter and a zero code unit.
const evaluate = globalThis.eval;
if (typeof evaluate === "function") {
    const pairs = [["[", "]"], ["<", ">"], ["é", "Ω"], ["\0", "!"], ["💡", ";"]];
    const formatters = pairs.map(([open, close]) => evaluate(
        "(function(tag, body, separate) {" +
        " const head = '#' + tag;" +
        " const tail = '<<' + tag + " + JSON.stringify(close) + ";" +
        " const start = head + " + JSON.stringify(open) + ";" +
        " if (separate) return [start,body,tail];" +
        " return start + body + tail;" +
        "})"
    ));
    for (let i = 0; i < 100; i++) {
        const j = i % pairs.length;
        const [open, close] = pairs[j];
        const tag = "v" + i, text = i % 2 ? "λ" : "text";
        const expected = ["#", tag, open, text, "<<", tag, close].join("");
        check(formatters[j](tag, text, false), expected);
        check(formatters[j](tag, text, true).join(""), expected);
    }
}
// A prefix is updated in a conditional, then reused by two mutually
// exclusive return paths. A failed coercion must leave the prefix intact.
function envelope(tag, keys, values, text, split, snapshots) {
    var head = "#" + tag;
    for (var i = 0; i < keys.length; ++i) {
        var key = keys[i], value = values[i];
        if (snapshots) snapshots.push(head);
        try {
            head = value === true ? head + ":" + key : head + ":" + key + "=>" + value + "!";
        } catch (e) {
            if (e !== "field") throw e;
            return head;
        }
    }
    var end = "<<" + tag + "]";
    var start = head + "[";
    if (split) return [start, text, end];
    else return start + text + end;
}
for (const size of [0, 1, 51, 54, 55, 56, 57, 61, 62, 63, 64, 80]) {
    const tag = "x".repeat(size);
    for (const val of ["v", "é", "中", "💡"]) {
        const key = ["a", "b", "c"];
        const values = [val, "z", true];
        const first = ["#", tag].join("");
        const next = [first, ":a=>", val, "!"].join("");
        const last = [next, ":b=>z!"].join("");
        const text = size % 2 === 0 ? "t" : "r".repeat(1024);
        const expected = [last, ":c[", text, "<<", tag, "]"].join("");
        check(envelope(tag, key, values, text, false), expected);
        check(envelope(tag, key, values, text, true).join(""), expected);
        const snapshots = [];
        check(envelope(tag, key, values, text, false, snapshots), expected);
        check(snapshots.join(","), [first, next, last].join(","));
        const bad = { [Symbol.toPrimitive]() { throw "field"; } };
        check(envelope(tag, key, [val, bad], text, false), next);
    }
}
// The two short word loads overlap for two- and three-unit literals.
// Check the first, middle and last code units before narrowing.
for (const tag of ["ab", "abc", "abcd", "λb", "aéz", "abΩd", "abc💡", "abcÿ", "a\0b"]) {
    const expected = ["#", tag, ":k=>v![body<<", tag, "]"].join("");
    check(envelope(tag, ["k"], ["v"], "body", false), expected);
}
console.log("fields ok");
