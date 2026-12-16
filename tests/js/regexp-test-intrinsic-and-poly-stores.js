// RegExp.prototype.test through its call-site intrinsic (src/intrinsics.rs,
// fs_regexp_test_fast in src/ecmascript/regexp.rs) with negated and /i
// single-class patterns, every observable step the built-in takes when its
// fast path must not apply, and objects whose property adds alternate layouts
// at one site: for-in copies into `{}` (src/string_lengths.rs) and one store
// site that sees several receiver shapes (src/lookups.rs).

const out = [];
let failures = 0;
function check(label, actual, expected) {
  if (actual !== expected) {
    failures++;
    out.push("FAIL " + label + ": got " + String(actual) + ", want " + String(expected));
  }
}

// 1. Single classes, answered by a scan of the class's set.
const lower = (c) => c >= 97 && c <= 122;
const upper = (c) => c >= 65 && c <= 90;
const SPACES = [0x09, 0x0a, 0x0b, 0x0c, 0x0d, 0x20, 0xa0, 0x1680, 0x2000, 0x2005, 0x200a,
  0x2028, 0x2029, 0x202f, 0x205f, 0x3000, 0xfeff];
const isSpace = (c) => SPACES.includes(c);
const classes = [
  [/["&<]/, (c) => c === 34 || c === 38 || c === 60],
  [/[^"&<]/, (c) => !(c === 34 || c === 38 || c === 60)],
  [/[A-Z]/, upper],
  [/[^A-Z]/, (c) => !upper(c)],
  [/[a-z0-9_-]/, (c) => lower(c) || (c >= 48 && c <= 57) || c === 95 || c === 45],
  [/[^a-z0-9_-]/, (c) => !(lower(c) || (c >= 48 && c <= 57) || c === 95 || c === 45)],
  [/[a-c]/i, (c) => (c >= 97 && c <= 99) || (c >= 65 && c <= 67)],
  [/[^a-c]/i, (c) => !((c >= 97 && c <= 99) || (c >= 65 && c <= 67))],
  [/[KS]/i, (c) => c === 75 || c === 83 || c === 107 || c === 115],
  [/[^\s]/, (c) => !isSpace(c)],
  [/[^\sx]/, (c) => !isSpace(c) && c !== 120],
  [/[^\s]/i, (c) => !isSpace(c)],
  [/[\sQ]/i, (c) => isSpace(c) || c === 81 || c === 113],
  [/[^a]/u, (c) => c !== 97],
  [/[^\d]/, (c) => !(c >= 48 && c <= 57)],
  [/[^\w]/, (c) => !(lower(c) || upper(c) || (c >= 48 && c <= 57) || c === 95)],
  [/[^\0]/, (c) => c !== 0],
];
const extra = [0, 8, 9, 32, 34, 38, 45, 60, 65, 75, 83, 90, 95, 97, 107, 115, 120, 122, 127,
  0x80, 0xa0, 0xe9, 0x131, 0x17f, 0x212a, 0x2028, 0x3000, 0x4e2d, 0xd83d, 0xfeff];
function subjects() {
  const list = ["", "abc", "class", "data-sku", "hello world", "x", "été", "中文",
    "a\u{1F600}b", "Cloud Instance Plan #1", "<b>&amp;</b>", "\"quoted\""];
  for (const c of extra) {
    const ch = String.fromCharCode(c);
    list.push(ch, "ab" + ch, ch + "zz", "ÿ" + ch + "ÿ", "中" + ch, ch + ch);
  }
  return list;
}
function expected(predicate, text) {
  for (let i = 0; i < text.length; i++) if (predicate(text.charCodeAt(i))) return true;
  return false;
}
let calls = 0;
for (const [re, predicate] of classes) {
  for (const text of subjects()) {
    const want = expected(predicate, text);
    // Literal, rope and flat subjects.
    const half = text.length >> 1;
    for (const subject of [text, text.slice(0, half) + text.slice(half), text.split("").join("")]) {
      check(re + ".test(" + JSON.stringify(subject) + ")", re.test(subject), want);
      calls++;
    }
  }
  check(re + " lastIndex", re.lastIndex, 0);
}
out.push("class tests " + calls);

// 2. What the built-in observes: the fast path must decline every time.
{
  const re = /[<>]/;
  let reads = 0;
  re.lastIndex = { valueOf() { reads++; return 0; } };
  check("lastIndex valueOf result", re.test("a<b"), true);
  check("lastIndex valueOf runs", reads, 1);
  re.test("ab");
  check("lastIndex valueOf runs again", reads, 2);
  re.lastIndex = 0;

  let strings = 0;
  const subject = { toString() { strings++; return "x>"; } };
  check("ToString subject", re.test(subject), true);
  check("ToString runs", strings, 1);
  check("number subject", /[0-9]/.test(42), true);
  check("undefined subject", /[d]/.test(), true);
  check("null subject", /[^nul]/.test(null), false);

  const own = /[a]/;
  let execs = 0;
  own.exec = function (s) { execs++; return null; };
  check("own exec result", own.test("a"), false);
  check("own exec runs", execs, 1);

  const saved = RegExp.prototype.exec;
  let protoExecs = 0;
  RegExp.prototype.exec = function (s) { protoExecs++; return saved.call(this, s); };
  check("prototype exec result", /[a]/.test("cat"), true);
  check("prototype exec runs", protoExecs, 1);
  RegExp.prototype.exec = saved;
  check("restored exec", /[a]/.test("cat"), true);
  check("restored exec does not run", protoExecs, 1);

  const g = /[ab]/g;
  check("global first", g.test("xaxb"), true);
  check("global lastIndex", g.lastIndex, 2);
  check("global second", g.test("xaxb"), true);
  check("global lastIndex 2", g.lastIndex, 4);
  check("global third", g.test("xaxb"), false);
  check("global lastIndex reset", g.lastIndex, 0);
  const y = /[ab]/y;
  check("sticky miss", y.test("xa"), false);
  y.lastIndex = 1;
  check("sticky hit", y.test("xa"), true);
  check("sticky lastIndex", y.lastIndex, 2);

  class Tagged extends RegExp {
    exec(s) { out.push("subclass exec " + s); return super.exec(s); }
  }
  check("subclass", new Tagged("[q]").test("aq"), true);

  const notRegExp = { test(s) { return "own " + s; } };
  check("other test method", notRegExp.test("z"), "own z");
  const borrowed = { test: RegExp.prototype.test };
  let threw = "none";
  try { borrowed.test("a"); } catch (e) { threw = e.constructor.name; }
  check("non-RegExp receiver", threw, "TypeError");
  const generic = { exec(s) { return s === "yes" ? {} : null; }, test: RegExp.prototype.test };
  check("generic receiver", generic.test("yes"), true);
  check("generic receiver miss", generic.test("no"), false);
  check("call", RegExp.prototype.test.call(/[z]/, "zz"), true);
  const bound = /[z]/.test.bind(/[y]/);
  check("bound", bound("y"), true);

  const extraProp = /[m]/;
  extraProp.flagged = 1;
  check("extra own property", extraProp.test("m"), true);
  Object.defineProperty(RegExp.prototype, "exec", { value: saved, writable: true, configurable: true });
  check("redefined exec", /[m]/.test("m"), true);
}

// 3. for-in copies into `{}` from alternating layouts (Preact's
// createElement): keys keep source order and every value lands.
function copy(u) {
  let key, ref;
  const e = {};
  for (const o in u) "key" == o ? key = u[o] : "ref" == o ? ref = u[o] : e[o] = u[o];
  return [e, key, ref];
}
const layouts = [
  { className: "a" },
  { category: "compute", items: 3 },
  { className: "b", "data-sku": "SKU-1" },
  { item: 1, key: 7 },
  { key: "k", className: "c", ref: 2 },
  { 0: "zero", className: "d", 1: "one" },
  {},
];
let copied = "";
for (let round = 0; round < 200; round++) {
  for (const layout of layouts) {
    const [e] = copy(layout);
    if (round === 199) copied += JSON.stringify(e) + ";";
  }
}
out.push(copied);

// A setter that Object.prototype gains after warm-up must run instead of an
// own add, and a frozen or non-extensible target keeps its keys.
let setterCalls = 0;
Object.defineProperty(Object.prototype, "category", {
  set(v) { setterCalls++; }, get() { return "inherited"; }, configurable: true,
});
const [withSetter] = copy({ category: "storage", items: 1 });
check("prototype setter runs", setterCalls, 1);
check("prototype setter no own", Object.prototype.hasOwnProperty.call(withSetter, "category"), false);
delete Object.prototype.category;
const [after] = copy({ category: "storage", items: 1 });
check("setter removed", JSON.stringify(after), '{"category":"storage","items":1}');
Object.defineProperty(Object.prototype, "readOnlyKey", { value: 1, writable: false, configurable: true });
const [readOnly] = copy({ readOnlyKey: 2, className: "x" });
check("read-only inherited", JSON.stringify(readOnly), '{"className":"x"}');
delete Object.prototype.readOnlyKey;
function copyInto(target, u) { for (const o in u) target[o] = u[o]; return target; }
"use strict";
const sealed = Object.preventExtensions({});
copyInto(sealed, { className: "a" });
check("non-extensible", Object.keys(sealed).length, 0);
const proxied = new Proxy({}, { set(t, k, v) { t[k] = "P" + v; return true; } });
copyInto(proxied, { className: "a" });
check("proxy target", proxied.className, "Pa");

// 4. One store site, several receiver layouts (Preact's `e.children = ...`).
function finish(e, children) { e.children = children; e.__ = 0; return e; }
let finished = "";
for (let round = 0; round < 200; round++) {
  for (const layout of layouts) {
    const [e] = copy(layout);
    const done = finish(e, round);
    if (round === 199) finished += Object.keys(done).join(",") + "=" + done.children + ";";
  }
}
out.push(finished);
let childSets = 0;
Object.defineProperty(Object.prototype, "children", {
  set(v) { childSets++; }, configurable: true,
});
const guarded = finish({ className: "z" }, 5);
check("store setter runs", childSets, 1);
check("store setter no own", Object.keys(guarded).join(","), "className,__");
delete Object.prototype.children;
check("store after delete", Object.keys(finish({ className: "z" }, 5)).join(","), "className,children,__");
const frozen = Object.freeze({ className: "f" });
finish(frozen, 1);
check("frozen", Object.keys(frozen).join(","), "className");
const arr = finish([], 3);
check("array receiver", arr.children, 3);

out.push(failures === 0 ? "ok" : "failures " + failures);
console.log(out.join("\n"));
