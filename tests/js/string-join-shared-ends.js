// A long second piece can leave the prefix and suffix in the same buffer.
// Keep the old header and append through aliases before inspecting it.
function check(value, expected) {
    if (value !== expected) throw new Error(JSON.stringify([value, expected]));
}
function add(a, b) { return a + b; }
function decorate(key, body, keep) {
    let head = "#" + key;
    if (keep) keep.push(head);
    const end = "::" + key + "]";
    const start = head + "[";
    if (typeof body !== "string") return start + String(body) + end;
    return start + body + end;
}
function fields(prefix, body, tail) {
    const left = "" + prefix;
    return left + "|" + body + ":=" + tail + ";";
}

const view = "0123456789".repeat(30);
const encoder = new TextEncoder();
for (const n of [0, 1, 62, 63, 64, 65, 95, 128, 256]) {
    const flat = view.slice(3, n + 3);
    const rope = add(flat, flat);
    for (const body of [flat, rope, add(rope, "ñ"), add(rope, "λ")]) {
        for (const key of ["a", view.slice(2, 9), "µ", "\udc00"]) {
            const saved = [];
            const ready = decorate(key, body, saved);
            const alias = add(saved[0], "more");
            const extra = add(ready, "!");
            const expected = ["#", key, "[", body, "::", key, "]"].join("");
            check(saved[0], ["#", key].join(""));
            check(alias, ["#", key, "more"].join(""));
            check(extra, expected + "!");
            check(encoder.encode(ready).join(","), encoder.encode(expected).join(","));
            check(ready, expected);
            check(ready.slice(body.length + key.length + 2), ["::", key, "]"].join(""));
        }
    }
}

const prefix = "#" + view.slice(8, 25);
const middle = add(view, view);
const both = fields(prefix, middle, prefix);
check(add(prefix, "tail"), ["#", view.slice(8, 25), "tail"].join(""));
check(both, [prefix, "|", middle, ":=", prefix, ";"].join(""));

let alias, conversions = 0;
const next = "#" + view.slice(8, 25);
const tail = { [Symbol.toPrimitive](hint) {
    check(hint, "default");
    conversions++;
    alias = add(next, "side effect");
    return "μ";
} };
check(fields(next, middle, tail), [next, "|", middle, ":=μ;"].join(""));
check(alias, next + "side effect");
check(conversions, 1);

// Short literal copies check width as they write. A late wide unit
// discards tentative bytes, including the last odd UTF-16 code unit.
for (const text of ["abc", "abé", "abλ", "abcd", "abcdefg", "abcdefλ", "abcdefgλ", "abcdefgh", "abcdefghé"]) {
    const before = "#" + view.slice(2, 21);
    const joined = add(before, text);
    const alternate = add(before, "again");
    check(before, ["#", view.slice(2, 21)].join(""));
    check(joined, [before, text].join(""));
    check(alternate, [before, "again"].join(""));
}

for (const unit of ["A", "é", "λ", String.fromCharCode(0xd800)]) {
    let result = unit;
    const prefixes = [];
    for (let n = 1; n <= 64; n++) {
        prefixes.push(result);
        result = add(result, unit);
    }
    for (let n = 1; n <= 64; n++) check(prefixes[n - 1], unit.repeat(n));
    check(result, unit.repeat(65));
}

const empty = view.slice(2, 2);
const same = add("key", empty);
check(typeof same, "string");
check({ key: 7 }[same], 7);
check(new Map([[same, 4]]).get("key"), 4);
check(add(empty, middle), middle);
check(add(middle, empty), middle);

let nested = middle;
for (let i = 0; i < 1100; i++) nested = decorate("q", nested, null);
check(nested, ["#q[".repeat(1100), middle, "::q]".repeat(1100)].join(""));
console.log("shared ends ok");
