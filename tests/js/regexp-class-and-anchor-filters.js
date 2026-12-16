// RegExp test/replace shapes answered without the matching engine
// (src/ecmascript/regexp.rs): a single class with \s or \0, and the first two
// code units of patterns whose every arm is anchored with ^. Each answer is
// checked against a direct computation, on literal, one-byte, two-byte and
// rope subjects, so a wrong set or filter shows up as a mismatch.

const out = [];
let failures = 0;
function check(label, actual, expected) {
  if (actual !== expected) {
    failures++;
    out.push("FAIL " + label + ": got " + String(actual) + ", want " + String(expected));
  }
}

const SPACES = [0x09, 0x0a, 0x0b, 0x0c, 0x0d, 0x20, 0xa0, 0x1680, 0x2000, 0x2005, 0x200a,
  0x2028, 0x2029, 0x202f, 0x205f, 0x3000, 0xfeff];
const isSpace = (c) => SPACES.includes(c);
const NOT_SPACES = [0x85, 0x180e, 0x200b, 0x1fff, 0x200d, 0x2060, 0xfffe, 0x7f, 0x08];

// Subjects in several representations. `rope` concatenates at run time.
function variants(text) {
  const half = text.length >> 1;
  const left = text.slice(0, half);
  const right = text.slice(half);
  return [text, left + right, [left, right].join(""), ("" + text).split("").join("")];
}

function charSubjects(codes) {
  const subjects = ["", "abc", "class", "data-sku", "hello world", "x", "été",
    "中文", "a\u{1F600}b", "Cloud Instance Plan #1"];
  for (const c of codes) {
    const ch = String.fromCharCode(c);
    subjects.push(ch, "ab" + ch, ch + "zz", "ÿ" + ch + "ÿ", "中" + ch);
  }
  return subjects;
}

// 1. Single classes with \s, \0, \b and escapes.
const classes = [
  [/[\s\n\\/='"\0<>]/, (c) => isSpace(c) || [10, 92, 47, 61, 39, 34, 0, 60, 62].includes(c)],
  [/[\s]/, isSpace],
  [/[\s]/u, isSpace],
  [/[a-c\s]/, (c) => isSpace(c) || (c >= 97 && c <= 99)],
  [/[\0x]/, (c) => c === 0 || c === 120],
  [/[\b]/, (c) => c === 8],
  [/[\d\s_]/, (c) => isSpace(c) || (c >= 48 && c <= 57) || c === 95],
  [/[\w\s-]/, (c) => isSpace(c) || c === 45 || c === 95 || (c >= 48 && c <= 57) || (c >= 65 && c <= 90) || (c >= 97 && c <= 122)],
  [/[\t-\r ]/, (c) => (c >= 9 && c <= 13) || c === 32],
  [/["&<]/, (c) => c === 34 || c === 38 || c === 60],
  [/[\s-x]/, (c) => isSpace(c) || c === 45 || c === 120],
  [/[\s]/i, isSpace],
];
const codes = [0, 8, 9, 10, 13, 32, 34, 38, 45, 47, 60, 61, 62, 92, 95, 99, 120, 160, 0x1680,
  0x2000, 0x200a, 0x2028, 0x202f, 0x205f, 0x3000, 0xfeff, ...NOT_SPACES];
for (const [re, member] of classes) {
  for (const subject of charSubjects(codes)) {
    let expected = false;
    for (let i = 0; i < subject.length; i++) if (member(subject.charCodeAt(i))) expected = true;
    for (const text of variants(subject)) {
      check(re + ".test(" + JSON.stringify(text) + ")", re.test(text), expected);
      check(re + ".search(" + JSON.stringify(text) + ")", text.search(re) >= 0, expected);
    }
    // Global replace of every member.
    let replaced = "";
    for (let i = 0; i < subject.length; i++) {
      replaced += member(subject.charCodeAt(i)) ? "_" : subject[i];
    }
    const global = new RegExp(re.source, re.flags + "g");
    check(global + " replace " + JSON.stringify(subject), subject.replace(global, "_"), replaced);
    check(global + " replace fn " + JSON.stringify(subject), subject.replace(global, () => "_"), replaced);
  }
}

// 2. Anchored arms: a filter on the first two units, the engine otherwise.
const p = /^(xlink|xmlns|xml)([A-Z])/;
const h = /^(?:accessK|auto[A-Z]|cell|ch|col|cont|cross|dateT|encT|form[A-Z]|frame|hrefL|inputM|maxL|minL|noV|playsI|popoverT|readO|rowS|src[A-Z]|tabI|useM|item[A-Z])/;
const words = ["", "x", "xl", "xm", "xml", "xmlA", "xmla", "xmlnsXlink", "xlinkHref", "xlink",
  "class", "className", "c", "ch", "cell", "colSpan", "cont", "auto", "autoFocus", "autofocus",
  "href", "hrefLang", "src", "srcSet", "srcset", "tabIndex", "itemProp", "item", "id",
  "é", "xé", "cé", "\u{1F600}", "data-sku", "onClick"];
function expectP(w) {
  for (const prefix of ["xlink", "xmlns", "xml"]) {
    if (w.startsWith(prefix) && w.length > prefix.length) {
      const c = w.charCodeAt(prefix.length);
      if (c >= 65 && c <= 90) return true;
    }
  }
  return false;
}
function expectH(w) {
  const arms = "accessK|auto[A-Z]|cell|ch|col|cont|cross|dateT|encT|form[A-Z]|frame|hrefL|inputM|maxL|minL|noV|playsI|popoverT|readO|rowS|src[A-Z]|tabI|useM|item[A-Z]".split("|");
  return arms.some((arm) => {
    const upper = arm.endsWith("[A-Z]");
    const text = upper ? arm.slice(0, -5) : arm;
    if (!w.startsWith(text)) return false;
    if (!upper) return true;
    const c = w.charCodeAt(text.length);
    return c >= 65 && c <= 90;
  });
}
for (const word of words) {
  for (const text of variants(word)) {
    check("p.test(" + JSON.stringify(text) + ")", p.test(text), expectP(word));
    check("h.test(" + JSON.stringify(text) + ")", h.test(text), expectH(word));
  }
}
// Captures after the filter: the record's group count is the pattern's.
check("p replace", "xlinkHref".replace(p, "$1:$2").toLowerCase(), "xlink:href");
check("p replace miss", "class".replace(p, "$1:$2"), "class");
const pg = /^(xml)([A-Z])/g;
check("pg fn miss", "class".replace(pg, (m, a, b) => a + "-" + b), "class");
check("pg fn", "xmlLang".replace(pg, (m, a, b, offset) => a + "-" + b + offset), "xml-L0ang");
check("pg fn again", "xmlSpace".replace(pg, (m, a, b) => [m, a, b].join("|")), "xmlS|xml|Space");
const fresh = /^(a)(b)?/g;
check("fresh fn", "ac".replace(fresh, (...args) => args.length + ":" + args[2]), "5:undefinedc");
check("fresh exec", JSON.stringify(/^(a)(b)?c/.exec("abc")), JSON.stringify(["abc", "a", "b"]));

// Shapes the filter must not take, or must take conservatively.
const cases = [
  [/^a|^b/, "b", true], [/^a|^b/, "c", false], [/^a|b/, "cb", true],
  [/^[a-c]+d/, "aabd", true], [/^[a-c]+d/, "ad", true], [/^[a-c]+d/, "dd", false],
  [/^a?b/, "b", true], [/^a*b/, "b", true], [/^a{0,2}b/, "b", true], [/^(?=a)/, "a", true],
  [/^b/m, "a\nb", true], [/^B/i, "b", true], [/^\d+px/, "12px", true], [/^\d+px/, "px", false],
  [/^\/foo/, "/foo", true], [/^\s*x/, "  x", true], [/^[^a]b/, "cb", true], [/^[^a]b/, "ab", false],
  [/^\bfoo/, "foo", true], [/^a+b/, "aab", true], [/^(?:a|bc)/, "a", true], [/^(?:ab|cd)/, "a", false],
  [/^(?:ab|cd)/, "c", false], [/^(?:ab|cd)/, "cd", true], [/^(?:ab|cd)/, "ce", false],
  [/^(?:a)b/, "ab", true], [/^(?:a)b/, "ac", false], [/^(a|b)+c/, "abac", true],
  [/^[a-z]/u, "\u{1F600}", false], [/^\u{1F600}/u, "\u{1F600}", true], [/^.a/, "ba", true],
  [/^a$/, "a", true], [/^a$/, "ab", false], [/^a\b/, "a b", true], [/^ab|^cd/, "c", false],
  [/^[\s]x/, "　x", true], [/^[\s]x/, "　y", false], [/^a[\s]/, "a ", true],
  [/^\0a/, "\0a", true], [/^-a/, "-a", true], [/^(?:)a/, "a", true], [/^(?:|a)b/, "b", true],
];
for (const [re, text, expected] of cases) {
  for (const subject of variants(text)) {
    check(re + ".test(" + JSON.stringify(subject) + ")", re.test(subject), expected);
  }
}
check("named", /^(?<x>a)b/.exec("ab").groups.x, "a");

// lastIndex for global and sticky receivers is unchanged by the filters.
const g = /^a/g;
check("g1", g.test("ab"), true);
check("g1 lastIndex", g.lastIndex, 1);
check("g2", g.test("ab"), false);
check("g2 lastIndex", g.lastIndex, 0);
const y = /[\s]/y;
check("y1", y.test(" a"), true);
check("y1 lastIndex", y.lastIndex, 1);
check("y2", y.test(" a"), false);
check("y2 lastIndex", y.lastIndex, 0);
// A non-numeric lastIndex is still converted once.
const counted = /[\s]/;
let conversions = 0;
counted.lastIndex = { valueOf() { conversions++; return 0; } };
check("valueOf", counted.test("a b"), true);
check("valueOf count", conversions, 1);
// A recompiled receiver uses its new pattern.
const re = /[\s]/;
check("before compile", re.test("a b"), true);
re.compile("^x(y)");
check("after compile", re.test("a b"), false);
check("after compile 2", re.test("xy"), true);
check("after compile groups", re.exec("xy")[1], "y");

out.push(failures === 0 ? "ok" : failures + " failures");
console.log(out.join("\n"));
