function same(actual, expected) {
  if (actual !== expected) throw new Error(String(actual) + " vs " + String(expected));
}
function table(columns, groups) {
  const rows = [];
  for (var round = 0; round < groups; round++) {
    var s = "";
    for (var j = 0; j < columns.length; j++) {
      const text = columns[j];
      s += `<li id="${j}">${text}</li>`;
    }
    rows.push(s);
  }
  return rows;
}
const values = ["x", "beta", "λ", "🙂", "É", "字", "\ud800", "\u0000"];
const columns = [];
for (let i = 0; i < 768; i++) columns.push(values[i % values.length]);
for (const cols of [[], ["a"], columns, ["x".repeat(4100)]]) {
  const expected = cols.map((text, j) => '<li id="' + j + '">' + text + '</li>').join("");
  for (const actual of table(cols, 4)) same(actual, expected);
}

// Escaping the outer iteration bypasses the inner block's normal exit.
function readAfterBreak() {
  outer: for (var row = 0; row < 3; row++) {
    var line = "";
    for (var col = 0; col < 5; col++) {
      line += "x";
      if (row === 1 && col === 2) break outer;
    }
  }
  return line;
}
same(readAfterBreak(), "xxx");

function readBeforeNextInit() {
  const prefixes = [];
  outer: for (var row = 0; row < 3; row++) {
    if (row) prefixes.push(line);
    var line = "";
    for (var col = 0; col < 5; col++) {
      line += "a";
      if (col === row + 1) continue outer;
    }
  }
  return prefixes.join(",");
}
same(readBeforeNextInit(), "aa,aaa");

function readAfterThrow() {
  try {
    for (let row = 0; row < 3; row++) {
      var line = "";
      for (let col = 0; col < 5; col++) {
        line += "x";
        if (col === 3) throw 1;
      }
    }
  } catch (err) {
    if (err !== 1) throw err;
    return line;
  }
}
same(readAfterThrow(), "xxxx");

function unreadOnContinue(flag) {
  const out = [];
  outer: for (let row = 0; row < 4; row++) {
    if (flag) {
      let result = "[";
      for (let col = 0; col < 8; col++) {
        result += "a";
        if (row & 1) continue outer;
      }
      out.push(result + "]");
    }
  }
  return out.join(",");
}
same(unreadOnContinue(true), "[aaaaaaaa],[aaaaaaaa]");
same(unreadOnContinue(false), "");

function aliased() {
  const prefixes = [];
  for (let row = 0; row < 2; row++) {
    let s = "";
    for (let col = 0; col < 4; col++) {
      s += "y";
      prefixes.push(s);
    }
    prefixes.push(s + "!");
  }
  return prefixes.join(",");
}
same(aliased(), "y,yy,yyy,yyyy,yyyy!,y,yy,yyy,yyyy,yyyy!");
console.log("ok");
