// Capture-free RegExp methods must preserve dynamic behavior even when
// replacement callbacks re-enter the matcher.
function check(actual, expected) {
    if (!Object.is(actual, expected)) throw Error(JSON.stringify([actual, expected]));
}
function typeError(fn) {
    let seen = false;
    try { fn(); } catch (e) { seen = e instanceof TypeError; }
    check(seen, true);
}
const pattern = /[&<>]/g;
const old = { valueOf() { throw Error("unobservable"); } };
pattern.lastIndex = old;
check("prefix<token>".search(pattern), 6);
check(pattern.lastIndex, old);
check("π😀雪".search(pattern), -1);
check(pattern.lastIndex, old);
pattern.lastIndex = -0;
check("😀&".search(pattern), 2);
check(pattern.lastIndex, -0);
check("kK".search(/[A-Z]/i), 0);
check("K".search(/[a-z]/i), -1);
check("K".search(/[a-z]/iu), 0);
check("aa1".search(/[\d]/), 2);
check("a1".search(/[\d]/y), -1);

for (const sample of ["", "no matches", "&", "<>", "<a>π雪&", "😀&<>\ud800", "ß<>&", "a".repeat(270) + "&" + "😀".repeat(55)]) {
    const text = ("!!!!" + sample + "!!").slice(4, -2);
    const expected = text.split("&").join(".").split("<").join(".").split(">").join(".");
    check(text.replace(pattern, "."), expected);
    check(text.replaceAll(pattern, "🚀"), expected.split(".").join("🚀"));
    check(pattern.lastIndex, 0);
    check(text.replace(pattern, ""), expected.split(".").join(""));
    check(text.replace(pattern, "$&"), text);
    check(text.replace(pattern, "$$"), expected.split(".").join("$"));
    check(text.replace(pattern, "$1"), expected.split(".").join("$1"));
    check(text.replace(pattern, "|".repeat(140)), expected.split(".").join("|".repeat(140)));
    const at = expected.indexOf(".");
    check(text.search(pattern), at);
    check(text.replace(pattern, () => "."), expected);
}

const many = "😀A&B<C>D" + "x".repeat(290) + "<>&";
const rx = /[&<>]/g;
let offsets = [];
let changes = [];
const result = many.replace(rx, function (ch, at, original) {
    "use strict";
    check(this, undefined);
    check(arguments.length, 3);
    check(original, many);
    check(ch, many.charAt(at));
    offsets.push(at);
    if (offsets.length === 1) {
        check(rx.lastIndex, 0);
        if (typeof rx.compile === "function") rx.compile("never", "g");
        rx.lastIndex = 32;
        rx.exec = () => { throw Error("old matcher must be retained"); };
    }
    check(rx.lastIndex, 32);
    check("aa4".replace(/[\d]/g, "x"), "aax");
    return { toString() { changes.push(at); return "#"; } };
});
check(offsets.join(","), "3,5,7,299,300,301");
check(changes.join(","), offsets.join(","));
check(result, "😀A#B#C#D" + "x".repeat(290) + "###");
check(rx.lastIndex, 32);

const frozen = /[ab]/g;
Object.defineProperty(frozen, "lastIndex", { value: 1, writable: false });
typeError(() => "ab".replace(frozen, "-"));
typeError(() => "ab".search(frozen));
const custom = /[ab]/g;
let calls = 0;
custom.exec = function () { calls++; return null; };
check("ab".replace(custom, "-"), "ab");
check("ab".search(custom), -1);
check(calls, 2);
check("abbaxb".replace(/[ab]/gy, "-"), "----xb");
check("a\u00a0b".replace(/[\s]/g, "-"), "a-b");
check("ab1cd".replace(/[^\d]/g, "-"), "--1--");
check("ab1cd".replace(/(\d)/g, "[$1]"), "ab[1]cd");

check("<a> <b>".replace(/[<>]/g, "$&$&"), "<<a>> <<b>>");
check("a&b".replace(/[&]/g, "$`($&)$'"), "aa(&)bb");
check("a&b".replace(/[&]/, "$`($&)$'"), "aa(&)bb");
check("a&b".replace(/[&]/g, "$<x>"), "a$<x>b");
check("a&b".replace(/[&]/g, "[$0$1$10$00]"), "a[$0$1$10$00]b");
check("a&b".replace(/[&]/, (s, i, whole) => whole + i + s), "aa&b1&b");
const single = /[<>]/;
let effects = 0;
single.lastIndex = { valueOf() { effects++; return 7; } };
check("a<>b".replace(single, "_"), "a_>b");
check(effects, 1);
const replacement = { toString() { effects++; single.exec = () => null; return "x"; } };
check("a<>b".replace(single, replacement), "a<>b");
check(effects, 2);
const nested = /[.]/g;
const log = [];
const output = "a.b.c.d.e".replace(nested, (s, i) => {
    log.push(i);
    if (i === 1) check("..".replace(nested, "x"), "xx");
    return i;
});
check(output, "a1b3c5d7e");
check(log.join(","), "1,3,5,7");
const frozenZero = /[!]/;
Object.freeze(frozenZero);
check("one!".replace(frozenZero, "."), "one.");
check("one!".search(frozenZero), 3);

check("ℕx9$".replace(/\w/g, "?"), "ℕ??$");
check("09abc".replace(/\d/g, "x"), "xxabc");
check("a.b".replace(/\./g, "_"), "a_b");
check("x\ty\0z".replace(/\0/g, "_"), "x\ty_z");
check("note".replace(/\b/g, "#"), "#note#");
check("a\bb".replace(/[\b]/g, "!"), "a!b");
const boundary = "a".repeat(258) + "&";
check(boundary.replace(/[&]/g, "$&"), boundary);
check("a".repeat(300).replace(/[a]/g, (s, i) => i === 145 ? "#" : s),
      "a".repeat(145) + "#" + "a".repeat(154));
console.log("regexp class strings passed");
