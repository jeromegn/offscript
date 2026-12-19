// Keep the original concatenations live across narrow and wide edge reads.
const prefixes = ["=>utf-8:", "èéö", "温😀い", "\uFEFFX", "\ud800", "\udc00"];
const suffixes = ["!\r\n", "åòô", "🍋", "😀!", "\uFEFF", "\ud800"];

function check(label, actual, expected) {
  if (actual !== expected) throw new Error(label + " " + String(actual).slice(0, 20));
}

function test(n) {
  for (let i = 0; i < prefixes.length; i++) {
    const head = prefixes[i], tail = suffixes[i];
    const core = "x".repeat(n) + (i % 2 === 0 ? "🍋" : "¤");
    const a = head + core;
    const b = a + tail;
    const c = "AA".repeat(95) + head;
    const d = (c.slice(190) + core) + ("P".repeat(78) + tail).slice(78);
    for (const x of [b, d]) {
      check("first", x.charCodeAt(0), head.charCodeAt(0));
      check("last", x.charCodeAt(x.length - 1), tail.charCodeAt(tail.length - 1));
      check("head", x.charAt(0), head[0]);
      check("tail", x[x.length - 1], tail[tail.length - 1]);
      check("prefix", x.startsWith(head), true);
      check("suffix", x.endsWith(tail), true);
      check("different", x.startsWith("z"), false);
      const prefix = x.slice(0, head.length);
      const suffix = x.substring(x.length - tail.length);
      check("slice cross", x.slice(0, head.length + 1), head + "x");
      check("span", x.endsWith(core + tail), true);
      check("start interior", x.startsWith("x", head.length), true);
      check("end interior", x.endsWith(core, head.length + core.length), true);
      check("boundary empty", x.endsWith("", 0), true);
      check("past end", Number.isNaN(x.charCodeAt(x.length)), true);
      check("saved prefix", prefix, head);
      check("saved suffix", suffix, tail);
    }
    check("alias", a, head + core);
  }
}
for (let n of [4, 63, 64, 119, 2000, 65540]) test(n);

let left = "", right = "";
for (let i = 0; i < 1300; i++) {
  const piece = (i % 2 ? "B" : "A").repeat(90);
  left = left + piece;
  right = piece + right;
}
check("deep left", left.charCodeAt(0), 65);
check("deep right", right.slice(-3), "AAA");
check("new right", left.slice(-3), "BBB");
check("new left", right.charCodeAt(0), 66);

// Both endpoints are slices with non-zero backing offsets.
const block = ("y" + "猫".repeat(94) + "z").slice(1, -1);
const joined = block + "x".repeat(2048) + block;
check("wide offset", joined.charCodeAt(0), 29483);
check("wide tail", joined.slice(-40), "猫".repeat(40));
check("wide prefix", joined.substring(0, 40), "猫".repeat(40));

let effects = "";
const receiver = { toString() { effects += "1"; return left; } };
const query = { [Symbol.match]: false, toString() { effects += "2"; return "AAA"; } };
const position = { valueOf() { effects += "3"; return 0; } };
check("generic", String.prototype.startsWith.call(receiver, query, position), true);
check("order", effects, "123");
console.log("ok");
