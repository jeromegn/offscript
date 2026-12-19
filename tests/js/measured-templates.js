function same(actual, expected, label) {
  if (actual !== expected) throw new Error(label + " mismatch");
}
function templates(a, b, c) {
  same(`#${a}`, "#" + a, "prefix");
  same(`${a}#`, a + "#", "suffix");
  same(`${a}:${b}`, a + ":" + b, "middle");
  same(`<${a}>`, "<" + a + ">", "one substitution");
  same(`\x3C${a}!!${b}\u003E`, "<" + a + "!!" + b + ">", "escapes");
  same(`a\0${a}\n${b}\t${c}z`, "a\0" + a + "\n" + b + "\t" + c + "z", "controls");
  same(`${a}x${b}y${c}z`, a + "x" + b + "y" + c + "z", "empty first");
  same(`a${a}x${b}y${c}`, "a" + a + "x" + b + "y" + c, "empty last");
  same(`a${a}${b}y${c}z`, "a" + a + b + "y" + c + "z", "empty middle");
  same(`${a}${b}${c}`, a + b + c, "no literals");
  same(`à${a}é${b}ø`, "à" + a + "é" + b + "ø", "Latin-1 literal");
  same(`a${a}é${b}雲${c}z`, "a" + a + "é" + b + "雲" + c + "z", "wide literal");
  same(`a${a}\uD83D${b}\uDEB2${c}z`, "a" + a + "\uD83D" + b + "\uDEB2" + c + "z", "surrogate");
}
for (const text of ["", "ascii", "é", "雲", "🚲", "\uD800", "\uDC00", "Ω".repeat(1024)]) {
  const slice = ("-" + text + "+").slice(1, -1);
  templates(text, "", slice);
  templates(slice, text, "");
}
function* paused() {
  return `<${yield "first"}: ${yield "second"}>`;
}
const iter = paused();
same(iter.next().value, "first", "suspend first");
same(iter.next("🚲").value, "second", "suspend second");
same(iter.next("done").value, "<🚲: done>", "resume");

let state = "initial";
const arg = {
  [Symbol.toPrimitive](hint) {
    state = hint;
    return "ok";
  }
};
same(`<${arg}=${state}>`, "<ok=string>", "conversion before next expression");
state = "initial";
try {
  const result = `<${Symbol()}=${arg}>`;
  throw new Error(result);
} catch (error) {
  if (!(error instanceof TypeError)) throw error;
}
same(state, "initial", "first failure");
console.log("ok");
