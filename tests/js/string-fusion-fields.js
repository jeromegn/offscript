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
console.log("fields ok");
