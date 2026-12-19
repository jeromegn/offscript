function check(actual, expected) {
    if (JSON.stringify(actual) !== JSON.stringify(expected)) throw Error(JSON.stringify([actual, expected]));
}
const mixed = "😀A&b<C>🚀";
const markers = /[&<>]/gu;
markers.lastIndex = 2;
check(mixed.match(markers), ["&", "<", ">"]);
check(markers.lastIndex, 0);
check("no markers".match(markers), null);
check(mixed.split(markers), ["😀A", "b", "C", "🚀"]);
check(mixed.split(markers, 2), ["😀A", "b"]);
check("||".split(/[|]/y), ["", "", ""]);
check("||".split(/[|]/y, 2), ["", ""]);
check("||".split(/[|]/y, 0), []);
check("".split(/[A]/), [""]);
check("X&".split(/[&]/u), ["X", ""]);
check("&&&abc".match(markers), ["&", "&", "&"]);

const tracker = /[&]/g;
tracker.lastIndex = { valueOf() { return 2; } };
check(tracker.test("a&b&"), true);
check(tracker.lastIndex, 4);
check(tracker.test("a&b&"), false);
check(tracker.lastIndex, 0);
const sticky = /[B]/uy;
sticky.lastIndex = 1;
check(sticky.test("😀B"), false);
check(sticky.lastIndex, 0);
sticky.lastIndex = 2;
check(sticky.test("😀B"), true);
check(sticky.lastIndex, 3);
const changing = /[a]/g;
if (typeof changing.compile === "function") {
    changing.lastIndex = { valueOf() { changing.compile("b", "g"); return 0; } };
    check(changing.test("b"), true);
    check(changing.lastIndex, 1);
}
let calls = 0;
const re = /[&]/g;
re.exec = function () { calls++; return null; };
check("a&b".match(re), null);
check(calls, 1);
class OwnSplit extends RegExp {
    static get [Symbol.species]() { return this; }
    exec(text) { calls++; return null; }
}
check("a&b".split(new OwnSplit("[&]", "g")), ["a&b"]);
check(calls, 4);
const frozen = /[a]/g;
Object.freeze(frozen);
let throws = 0;
for (const action of [() => frozen.test("a"), () => frozen.test("b"), () => "a".match(frozen)]) {
    try { action(); }
    catch (e) { if (e instanceof TypeError) throws++; }
}
check(throws, 3);
check("a1b2".split(/(\d)/), ["a", "1", "b", "2", ""]);
check("a b\u00a0c".split(/[\s]/), ["a", "b", "c"]);
check("a b\u00a0c".match(/[\s]/g), [" ", "\u00a0"]);
check("0a12".match(/\d/g), ["0", "1", "2"]);
check("a9b7c".split(/\d/g), ["a", "b", "c"]);
check("a\u00a0b".split(/\s/), ["a", "b"]);
check("π٣b7".match(/\w/gu), ["b", "7"]);
check("a\rb\nc".split(/\n/), ["a\rb", "c"]);
check("abc".split(/\b/), ["abc"]);
check("a4b5c".split(/\d/, { valueOf() { return 2; } }), ["a", "b"]);
const splitRx = /[&]/;
if (typeof splitRx.compile === "function") {
    const limit = { valueOf() { splitRx.compile("[!]", "g"); return 5; } };
    check("x&y!z".split(splitRx, limit), ["x", "y!z"]);
}
const locked = /[ab]/g;
Object.defineProperty(locked, "lastIndex", { value: 0, writable: false });
let rejected = false;
try { "ab".match(locked); }
catch (e) { rejected = e instanceof TypeError; }
check(rejected, true);
const mixedGroups = /(a)(b)/g;
mixedGroups.lastIndex = { valueOf() { throw Error("must reset index before use"); } };
check("cabdab".match(mixedGroups), ["ab", "ab"]);
check(mixedGroups.lastIndex, 0);
check("empty".match(/[x]/g), null);
check("abc".split(/(?=b)/), ["a", "bc"]);
console.log("regexp class collects passed");
