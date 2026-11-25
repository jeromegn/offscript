function check(condition, message) {
  if (!condition) throw new Error(message);
}

function scan(subject, pattern, expected) {
  // Force records for both operations to materialize before the subject scan.
  const test = new RegExp(pattern);
  test.test("");
  check(test.test(subject) === (expected.length !== 0), "test " + pattern);

  const replace = new RegExp(pattern, "g");
  replace.test("");
  replace.lastIndex = 7;
  const offsets = [];
  const result = subject.replace(replace, function (match, at, input) {
    check(input === subject && match === subject[at], "callback arguments");
    offsets.push(at);
    return "λ";
  });
  check(replace.lastIndex === 0, "global replace resets lastIndex");
  check(offsets.join(",") === expected.join(","), "offsets " + pattern);
  let rebuilt = subject;
  for (let i = expected.length - 1; i >= 0; i--) {
    const at = expected[i];
    rebuilt = rebuilt.slice(0, at) + "λ" + rebuilt.slice(at + 1);
  }
  check(result === rebuilt, "result " + pattern);
}

scan("", "[Aa]", []);
scan("..2..3", "[23]", [2, 5]);
scan("ßßAß", "[Ab]", [2]);
scan(String.fromCharCode(46, 46, 33, 46, 64), "[!@]", [2, 4]);
scan(String.fromCharCode(32, 255, 225, 33, 224, 32).slice(1, 5), "[!2]", [2]);
scan(String.fromCharCode(321, 946, 65, 946, 66), "[AB]", [2, 4]);
scan(String.fromCharCode(55357, 56832, 33, 55296, 65, 56320), "[!A]", [2, 4]);
scan("!x!x!", "[!]", [0, 2, 4]);
scan(".".repeat(254) + "A", "[A]", [254]);
scan(".".repeat(255) + "A", "[A]", [255]);

check("a\u00a0\t\u2028b".replace(/\s+/g, "-") === "a-b", "Unicode whitespace");
check("é div_9-az #x".match(/[a-zA-Z0-9_-]+/g).join("|") === "div_9-az|x", "ranges");
const sticky = /[!A]/gy;
sticky.lastIndex = 1;
check(!sticky.test("!xA") && sticky.lastIndex === 0, "sticky fallback");
