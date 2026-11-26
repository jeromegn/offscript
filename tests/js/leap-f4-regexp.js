function assertEq(actual, expected, label) {
    if (actual !== expected) {
        throw new Error(label + ": expected " + JSON.stringify(expected) + ", got " + JSON.stringify(actual));
    }
}

// 1. ASCII class expansion: ranges, escapes, single chars, /i (non-Unicode vs Unicode)
assertEq(/[a-z]/.test("ABC123"), false, "range a-z miss");
assertEq(/[a-z]/.test("ABCx123"), true, "range a-z hit");
assertEq(/[A-Z]/.test("abc123"), false, "range A-Z miss");
assertEq(/[A-Z]/.test("abcZ123"), true, "range A-Z hit");
assertEq(/[0-9]/.test("abcdef"), false, "range 0-9 miss");
assertEq(/[0-9]/.test("abc7def"), true, "range 0-9 hit");
assertEq(/[a-z]/i.test("HELLO"), true, "icase a-z on upper");
assertEq(/[A-Z]/i.test("hello"), true, "icase A-Z on lower");
assertEq(/[a-z]/i.test("12345"), false, "icase a-z miss");
// Non-Unicode /i must NOT match Kelvin sign (U+212A) or long s (U+017F); Unicode /iu MUST match!
assertEq(/[a-z]/i.test("\u017f"), false, "non-unicode icase long-s");
assertEq(/[a-z]/i.test("\u212a"), false, "non-unicode icase kelvin");
assertEq(/[a-z]/iu.test("\u017f"), true, "unicode icase long-s");
assertEq(/[a-z]/iu.test("\u212a"), true, "unicode icase kelvin");
assertEq(/[k]/i.test("\u212a"), false, "single non-unicode icase kelvin");
assertEq(/[k]/iu.test("\u212a"), true, "single unicode icase kelvin");
assertEq(/k/i.test("\u212a"), false, "literal non-unicode icase kelvin");
assertEq(/k/iu.test("\u212a"), true, "literal unicode icase kelvin");

// Escapes inside ASCII classes: \n, \r, \t, \f, \v, \d, \w, \-, \[, \], \\, \/
assertEq(/[\r\n\t ]/.test("no_whitespace_here"), false, "ws class miss");
assertEq(/[\r\n\t ]/.test("has\ttab"), true, "ws class tab");
assertEq(/[\r\n\t ]/.test("has\nnewline"), true, "ws class nl");
assertEq(/[\r\n\t ]/.test("has\rreturn"), true, "ws class cr");
assertEq(/[\r\n\t ]/.test("\u00a0"), false, "explicit ascii ws does not match nbsp");
assertEq(/\s/.test("\u00a0"), true, "backslash-s matches nbsp");
assertEq(/[\s]/.test("\u00a0"), true, "class backslash-s matches nbsp");
assertEq(/[\d]/.test("abc"), false, "class d miss");
assertEq(/[\d]/.test("a9c"), true, "class d hit");
assertEq(/[\w]/.test("---"), false, "class w miss");
assertEq(/[\w]/.test("-_-"), true, "class w underscore");
assertEq(/[-a]/.test("-"), true, "leading dash");
assertEq(/[a-]/.test("-"), true, "trailing dash");
assertEq(/[a-z-9]/.test("-"), true, "dash after range");
assertEq(/[a-z-9]/.test("9"), true, "digit after range-dash");
assertEq(/[a-z-9]/.test("0"), false, "digit outside range-dash");
assertEq(/[a-\d]/.test("-"), true, "annex-b range with class escape");
assertEq(/[a-\d]/.test("5"), true, "annex-b range with class escape digit");
assertEq(/[a-\d]/.test("b"), false, "annex-b range with class escape non-match");

// Single literal ASCII character patterns
assertEq(/:/.test("abc:def"), true, "single colon hit");
assertEq(/:/.test("abcdef"), false, "single colon miss");
assertEq(/a/i.test("XYZ_A_123"), true, "single icase hit");
assertEq(/a/i.test("XYZ_B_123"), false, "single icase miss");
assertEq(/\./.test("abc"), false, "escaped dot is not wild");
assertEq(/./.test("a"), true, "dot matches");
assertEq(/./.test("\n"), false, "dot rejects newline");

// Dynamic strings (StringBytes, slices, UTF-16 StringChars) through ASCII scan
const dynFlat = "plain-" + "ascii-" + "string";
const dynHit = "plain-" + "ascii-" + "a<b";
const dynWide = "héllo😀" + "world";
const dynWideHit = "héllo😀" + "1&2";
assertEq(/[&<>"']/.test(dynFlat), false, "dynFlat miss");
assertEq(/[&<>"']/.test(dynHit), true, "dynHit hit");
assertEq(/[&<>"']/.test(dynWide), false, "dynWide miss");
assertEq(/[&<>"']/.test(dynWideHit), true, "dynWideHit hit");
assertEq(/[a-z]/.test(dynFlat.slice(6, 11)), true, "slice hit");
assertEq(/[A-Z]/.test(dynFlat.slice(6, 11)), false, "slice miss");

// 2. Replace with ASCII class (0, 1, 2, 3+ matches, static & dynamic, lazy literal)
const htmlEsc = /[&<>"']/g;
const escMap = { "&": "&amp;", "<": "&lt;", ">": "&gt;", "\"": "&quot;", "'": "&#39;" };
assertEq("no_entities_here".replace(htmlEsc, ch => escMap[ch]), "no_entities_here", "replace 0");
assertEq("a&b".replace(htmlEsc, ch => escMap[ch]), "a&amp;b", "replace 1");
assertEq("<a>".replace(htmlEsc, ch => escMap[ch]), "&lt;a&gt;", "replace 2");
assertEq("<a href=\"x\">&'y'</a>".replace(htmlEsc, ch => escMap[ch]), "&lt;a href=&quot;x&quot;&gt;&amp;&#39;y&#39;&lt;/a&gt;", "replace 3+");
assertEq(htmlEsc.lastIndex, 0, "replace resets lastIndex");

// 3. Observable ToString(S), custom exec, non-Number lastIndex with valueOf, readonly lastIndex
let order = [];
const reObs = /[a-z]/;
reObs.lastIndex = { valueOf() { order.push("lastIndex"); return 0; } };
const argObj = { toString() { order.push("toString"); return "abc"; } };
assertEq(reObs.test(argObj), true, "observable test result");
assertEq(order.join(","), "toString,lastIndex", "ToString before lastIndex");

const reCustomExec = /[a-z]/;
let customCalled = 0;
reCustomExec.exec = function(s) { customCalled++; return null; };
assertEq(reCustomExec.test("abc"), false, "custom exec overrides ascii fast path");
assertEq(customCalled, 1, "custom exec called once");

const reReadonly = /[a-z]/g;
Object.defineProperty(reReadonly, "lastIndex", { value: 0, writable: false });
let threwReadonly = false;
try { reReadonly.test("abc"); } catch (e) { threwReadonly = e instanceof TypeError; }
assertEq(threwReadonly, true, "readonly lastIndex throws TypeError on g test");

// Coercion may replace the matcher, exec, or the lastIndex cell.
for (const method of ["exec", "test"]) {
    const re = /old/;
    const subject = { toString() { re.compile("(new)", "g"); return "new"; } };
    const match = re[method](subject);
    if (method === "exec") assertEq(match && match[1], "new", "exec reads the recompiled matcher");
    else assertEq(match, true, "test reads the recompiled matcher");
    assertEq(re.lastIndex, 3, "recompiled global matcher updates lastIndex");
}
const reMutateExec = /x/;
assertEq(reMutateExec.test({ toString() {
    reMutateExec.exec = () => null;
    return "x";
} }), false, "test observes exec installed during coercion");

const reMutateIndex = /x/g;
reMutateIndex.lastIndex = { valueOf() {
    Object.defineProperty(reMutateIndex, "lastIndex", { value: 0, writable: false });
    return 0;
} };
let threwMutatedIndex = false;
try { reMutateIndex.exec("x"); } catch (e) { threwMutatedIndex = e instanceof TypeError; }
assertEq(threwMutatedIndex, true, "exec observes lastIndex made readonly during coercion");

const reRecompileIndex = /old/;
reRecompileIndex.lastIndex = { valueOf() {
    reRecompileIndex.compile("(new)", "y");
    return 1;
} };
const recompMatch = reRecompileIndex.exec("xnew");
assertEq(recompMatch && recompMatch[1], "new", "exec reads the matcher after lastIndex coercion");
assertEq(reRecompileIndex.lastIndex, 4, "exec reads the sticky flag after coercion");

const reIndex = /x/g;
for (const [initial, match, next] of [[NaN, true, 1], [-0, true, 1], [-3, true, 1],
    [0.9, true, 1], [1.9, false, 0], [Infinity, false, 0], [2 ** 53, false, 0]]) {
    reIndex.lastIndex = initial;
    assertEq(reIndex.test("x"), match, "global lastIndex ToLength " + initial);
    assertEq(reIndex.lastIndex, next, "global lastIndex update " + initial);
}
const reEmpty = /(?:)/gy;
reEmpty.lastIndex = 1;
assertEq(reEmpty.exec("x").index, 1, "empty match at end");
assertEq(reEmpty.lastIndex, 1, "exec leaves lastIndex at empty match end");
reEmpty.lastIndex = 2;
assertEq(reEmpty.exec("x"), null, "sticky lastIndex past end");
assertEq(Object.is(reEmpty.lastIndex, 0), true, "sticky miss resets to positive zero");

// 4. Subject caching MRU: alternating String/StaticString, sticky loops, slices, Unicode surrogate adjustment
const doc = "let x = 42; let y = 'hi'; ";
const tok = /\s+|([a-z]+)|(\d+)|'([^']*)'|([=;])/y;
let out = [];
while (tok.lastIndex < doc.length) {
    const m = tok.exec(doc);
    if (!m) break;
    if (m[1]) out.push("id:" + m[1]);
    else if (m[2]) out.push("num:" + m[2]);
    else if (m[3]) out.push("str:" + m[3]);
    else if (m[4]) out.push("op:" + m[4]);
}
assertEq(out.join("|"), "id:let|id:x|op:=|num:42|op:;|id:let|id:y|op:=|str:hi|op:;", "sticky tokenizer");

// Alternating static and dynamic subjects with different lengths and slices
const altRe = /^([a-z]+)(\d+)$/;
const st = "alpha12";
const dy = "be" + "ta34";
for (let i = 0; i < 20; i++) {
    const m1 = altRe.exec(st);
    const m2 = altRe.exec(dy);
    const m3 = altRe.exec(dy.slice(1));
    assertEq(m1[1] + ":" + m1[2], "alpha:12", "alt static");
    assertEq(m2[1] + ":" + m2[2], "beta:34", "alt dynamic");
    assertEq(m3[1] + ":" + m3[2], "eta:34", "alt slice");
}

// Named groups + d-flag indices still work cleanly
const namedRe = /(?<word>[a-z]+)-(?<num>\d+)/d;
const nm = namedRe.exec("foo-99");
assertEq(nm.groups.word, "foo", "named group word");
assertEq(nm.groups.num, "99", "named group num");
assertEq(nm.indices[1][0] + "," + nm.indices[1][1], "0,3", "d-flag indices");

// Unicode astral surrogate boundary with lastIndex in middle of surrogate pair
const astral = "😀a";
const uRe = /😀/gu;
uRe.lastIndex = 1; // middle of surrogate pair should back up to 0
const um = uRe.exec(astral);
assertEq(um !== null && um.index === 0 && uRe.lastIndex === 2, true, "unicode surrogate backup");

// Backtracking, multiline (/m), dotAll (/s), and unicodeSets (/v) flags
const btRe = /^(a+)+b$/;
assertEq(btRe.test("aaaaab"), true, "backtracking hit");
assertEq(btRe.test("aaaaaaaaaaaaac"), false, "backtracking miss");
assertEq(/^foo$/m.test("bar\nfoo\nbaz"), true, "multiline match");
assertEq(/^foo$/.test("bar\nfoo\nbaz"), false, "non-multiline miss");
assertEq(/a.b/s.test("a\nb"), true, "dotAll matches newline");
assertEq(/a.b/.test("a\nb"), false, "non-dotAll rejects newline");
assertEq(/[[a-z]--[aeiou]]/v.test("a"), false, "unicodeSets set subtraction excludes vowel");
assertEq(/[[a-z]--[aeiou]]/v.test("b"), true, "unicodeSets set subtraction keeps consonant");
assertEq(/[a-z]/v.test("m"), true, "unicodeSets basic class");

// Unmatched optional capture groups must be own undefined properties (not holes),
// and duplicate named groups must pick the participating alternative.
const optM = /(a)(b)?/.exec("a");
assertEq(2 in optM, true, "unmatched group is own property, not hole");
assertEq(optM[2], undefined, "unmatched group is undefined");
const dupNamed = /(?:(?<x>a)|(?<x>b))/;
assertEq(dupNamed.exec("a").groups.x, "a", "dup named group alt 1");
assertEq(dupNamed.exec("b").groups.x, "b", "dup named group alt 2");

// Empty static literal subject repeated across subject-buffer evictions
const evictRe = /^a*$/;
assertEq(evictRe.test(""), true, "empty static before evict");
for (let i = 0; i < 6; i++) assertEq(evictRe.test("a".repeat(i + 1) + "b"), false, "evict slot " + i);
assertEq(evictRe.test(""), true, "empty static after evict");
assertEq(evictRe.test("aa" + "aa"), true, "dynamic string after empty static");

console.log("leap-f4-regexp ok");
