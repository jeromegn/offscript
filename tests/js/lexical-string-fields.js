function check(actual, expected) {
  if (actual !== expected) throw new Error("expected " + expected + " got " + actual);
}
function boxed(tag, body, close, cold) {
  const head = "#" + tag;
  const left = head + ":";
  const right = "::" + close + "!";
  if (cold) return [left, right, body];
  return left + body + right;
}
function reassigned(tag, body, close, mode) {
  let head = "#" + tag;
  let left = head + ":";
  let right = "::" + close + "!";
  if (mode === 1) left = "changed:";
  if (mode === 2) right += "?";
  return left + body + right;
}
function before(tag, body, close, read) {
  if (read) return left;
  let head = "#" + tag;
  let left = head + ":";
  let right = "::" + close + "!";
  return left + body + right;
}
const events = [];
const item = (name, value) => ({ [Symbol.toPrimitive](hint) { events.push(name + hint); return value; } });
check(boxed(item("a", "x"), item("b", "y"), item("c", "z"), false), "#x:y::z!");
check(events.join(" "), "adefault cdefault bdefault");
let threw = false;
try { before("x", "y", "z", true); } catch (e) { threw = e instanceof ReferenceError; }
check(threw, true);
check(before("x", "y", "z", false), "#x:y::z!");
for (const text of ["", "ok", "a".repeat(64), "☀".repeat(2048), "🔍", "\ud800"]) {
  const want = ["#tag:", text, "::end!"].join("");
  check(boxed("tag", text, "end", false), want);
  check(boxed("tag", text, "end", true).join("/"), "#tag:/::end!/" + text);
  check(reassigned("tag", text, "end", 0), want);
  check(reassigned("tag", text, "end", 1), "changed:" + text + "::end!");
  check(reassigned("tag", text, "end", 2), want + "?");
}
console.log("ok");
