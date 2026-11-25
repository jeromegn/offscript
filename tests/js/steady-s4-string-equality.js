function check(condition, message) {
  if (!condition) throw new Error(message);
}
function eq(a, b) {
  return a === b && !(a !== b);
}

const nan = Number("not a number");
const number = Number("3.14");
const object = {};
const symbol = Symbol("a");
const text = String.fromCharCode(97, 233, 0x100, 0xd83d, 0xde00);
check(!eq(nan, nan) && !eq(nan, Number("x")), "NaN");
check(eq(-0, +0) && eq(number, number) && eq(number, Number("3.14")), "numbers");
check(eq(object, object) && !eq(object, {}), "objects");
check(eq(symbol, symbol) && !eq(symbol, Symbol("a")), "symbols");
check(eq(text, text) && eq(text, "aéĀ😀") && !eq(text, "aéĀ😁"), "strings");
check(eq(true, true) && !eq(true, 1) && eq(null, null) && eq(undefined, undefined) &&
  !eq(null, undefined), "immediates");

function concat(a, b) { return a + b; }
for (const [lhs, rhs, expected] of [
  ["", "", ""], ["", text, "aéĀ😀"], [text, "", "aéĀ😀"],
  [String.fromCharCode(97, 98, 99), "defg", "abcdefg"],
  ["abéde", String.fromCharCode(233, 102), "abédeéf"],
  ["abcĀe", "é", "abcĀeé"], ["abcd", "abcdĀefg", "abcdabcdĀefg"],
  ["abc\ud83d", "\ude00def", "abc😀def"], ["abcdefgh", "\ud800", "abcdefgh\ud800"],
]) {
  check(eq(concat(lhs, rhs), expected), "concat " + expected);
}
let owner = concat("abc", "d");
let held = owner;
let ownerResult = concat(owner, "é");
check(held === "abcd" && ownerResult === "abcdé", "ownership transfer");
let fork = concat(held, "Ā");
check(fork === "abcdĀ" && ownerResult === "abcdé", "aliased prefix and wide suffix");
for (let i = 0; i < 120; i++) ownerResult = concat(ownerResult, "px");
check(ownerResult.length === 245 && ownerResult.slice(-6) === "pxpxpx", "builder capacity");
const tail = "abcé".repeat(50);
let rope = concat("a", tail);
for (let i = 0; i < 180; i++) rope = concat("β", rope);
check(rope.length === 381 && rope.slice(179) === "βa" + tail, "wide rope");
