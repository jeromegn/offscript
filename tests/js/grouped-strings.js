function same(a, b, label) {
  if (a !== b) throw new Error(label + " mismatch");
}
function template(a, b, c, d) {
  return `<article id="${a}"><b>${b}</b><span title="${c}">${d}</span></article>`;
}
function raw(a, b, c, d) {
  return String.raw`<article id="${a}"><b>${b}</b><span title="${c}">${d}</span></article>`;
}
function concat(a, b, c, d) {
  return '<article id="'.concat(a, '"><b>', b, '</b><span title="', c, '">', d, '</span></article>');
}
function expected(a, b, c, d) {
  return ['<article id="', a, '"><b>', b, '</b><span title="', c, '">', d, '</span></article>'].join("");
}
function verify(a, b, c, d) {
  const result = expected(a, b, c, d);
  same(template(a, b, c, d), result, "template");
  same(raw(a, b, c, d), result, "raw");
  same(concat(a, b, c, d), result, "concat");
}
const slice = "abc-prefix-xyz".slice(4, 10);
const rope = "view:".repeat(15) + slice + "!".repeat(21);
for (const n of [0, 1, 7, 8, 31, 32, 63, 64, 65, 95, 96, 126, 127, 128, 129, 254, 255, 256, 511, 512, 513, 2048]) {
  const s = "x".repeat(n);
  verify(slice, s, "É", "ok");
  verify(s, "", "Ω𐐀", "\ud800");
  verify("", "", s, "");
}
verify(slice, rope, "héllo", "ok");
verify(rope, "", slice, "🚲");
same(rope, ["view:".repeat(15), slice, "!".repeat(21)].join(""), "source alias");
same("".concat("aa", "", "bb", "cc"), "aabbcc", "empty receiver");
same("a".concat("", "", "", ""), "a", "empty arguments");
same("a".concat("b", "c", "", "d", ""), "abcd", "empty after prefix");
same("x".repeat(70).concat("!", "\ud83d", "\udeb2", "?"), "x".repeat(70) + "!🚲?", "paired surrogates");
same("a".concat("b", "c", 7, undefined, null, false, 99n), "abc7undefinednullfalse99", "non-string arguments");
same(`${""}${""}${slice}${""}`, slice, "one dynamic piece");

let trace = "";
function marker(id) {
  return {
    [Symbol.toPrimitive](hint) {
      trace += id + ":" + hint + " ";
      return id;
    }
  };
}
same(template(marker("a"), marker("b"), marker("c"), marker("d")), expected("a", "b", "c", "d"), "template hints");
same(trace, "a:string b:string c:string d:string ", "template order");
trace = "";
same("p".concat("x", "y", "z", marker("a"), "q", marker("b")), "pxyzaqb", "prefix fallback");
same(trace, "a:string b:string ", "concat order");
trace = "";
same(String.prototype.concat.call(marker("p"), "a", "b", marker("c"), "d"), "pabcd", "receiver");
same(trace, "p:string c:string ", "receiver order");
trace = "";
try {
  "p".concat("x", "y", "z", marker("a"), Symbol(), marker("b"));
  throw new Error("expected Symbol throw");
} catch (error) {
  if (!(error instanceof TypeError)) throw error;
}
same(trace, "a:string ", "first failure");
const args = ["x", "y", "z", { toString() {
  args[0] = "changed";
  args[4] = "changed";
  return "a";
} }, "q"];
same(String.prototype.concat.apply("p", args), "pxyzaq", "argument snapshot");

trace = "";
const source = {
  get 0() { trace += "L"; return "left"; },
  get 1() { trace += "M"; return "middle"; },
  get 2() { trace += "R"; return "right"; },
  length: 3
};
same(String.raw({ raw: source }, marker("x"), marker("y")), "leftxmiddleyright", "raw object");
same(trace, "Lx:string My:string R", "raw order");

function three(a, b) {
  return "<" + a + b;
}
function four(a, b) {
  return "<" + a + b + ">";
}
function five(a, b, c) {
  return "<" + a + b + c + ">";
}
function repeat(prefix, suffix) {
  return prefix + ":" + suffix + ";";
}
for (const len of [0, 1, 2, 60, 61, 62, 63, 64, 65, 121, 122, 123, 124, 125, 126, 127, 128, 129]) {
  for (const value of ["x", "ç", "火"]) {
    const a = ("-" + value.repeat(len) + "+").slice(1, -1);
    same(three(a, "!"), ["<", a, "!"].join(""), "three pieces");
    same(four(value, a), ["<", value, a, ">"].join(""), "four pieces");
    same(five(a, "!", value), ["<", a, "!", value, ">"].join(""), "five pieces");
    const appended = repeat(a, "x");
    same(repeat(a, "y"), [a, ":y;"].join(""), "reused source");
    same(appended, [a, ":x;"].join(""), "saved prefix");
    same(a, value.repeat(len), "unchanged source");
  }
}
trace = "";
same(five("x".repeat(69), marker("m"), marker("n")), "<" + "x".repeat(69) + "mn>", "plus order");
same(trace, "m:default n:default ", "plus default hint");
console.log("ok");
