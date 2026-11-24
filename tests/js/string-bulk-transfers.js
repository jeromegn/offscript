// Bulk transfers between string arrays and linear memory: string literals
// (one-byte and two-byte), RegExp subject staging, and the ASCII class scan
// used by RegExp test and global functional replace.
function check(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ": " + JSON.stringify(actual) + " !== " + JSON.stringify(expected));
}
function units(text) {
  const out = [];
  for (let i = 0; i < text.length; i++) out.push(text.charCodeAt(i));
  return out.join(",");
}
const opaque = x => x;

// Literals of every width, copied out of linear memory.
const latin = "café crème brûlée ÿ\u0080";
const wide = "日本語—text😀𐏿";
const ascii = "plain ascii literal with seventeen+ units for the vector path";
check(units(latin), "99,97,102,233,32,99,114,232,109,101,32,98,114,251,108,233,101,32,255,128", "latin literal");
check(units(wide), "26085,26412,35486,8212,116,101,120,116,55357,56832,55296,57343", "wide literal");
check(ascii.length, 61, "ascii literal");
for (const [text, label] of [[latin, "latin"], [wide, "wide"], [ascii, "ascii"]]) {
  let joined = "";
  for (let i = 0; i < 40; i++) joined += opaque(text) + `${i}` + "[" + text.slice(i % text.length) + "]";
  let expected = [];
  for (let i = 0; i < 40; i++) expected.push(units(text), units(String(i)), "91", units(text.slice(i % text.length)), "93");
  check(units(joined), expected.filter(x => x).join(","), "concatenation " + label);
}
const longLiteral = "0123456789abcdef".repeat(1).concat("ghijklmnopqrstuv0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ!@#$%^&*()_+-=[]{};':,./<>?`~ \t\n");
check(("é" + longLiteral).slice(1), longLiteral, "latin slice");
check({ [latin]: 1 }[latin], 1, "latin key");
check(Object.keys({ "日本": 1, "ascii-key": 2, "été": 3 }).join("|"), "日本|ascii-key|été", "literal keys");

// Class scans: test, at and beyond the old 64-unit bound, every backing.
const cls = /[&<>"'`=]/;
const pad = n => "x".repeat(n);
for (const n of [0, 1, 63, 64, 65, 254, 255, 256, 4095, 4096, 4097, 65536]) {
  check(cls.test(pad(n)), false, "no match " + n);
  check(cls.test(pad(n) + "="), true, "match at end " + n);
  check(cls.test("<" + pad(n)), true, "match at start " + n);
  check(cls.test(pad(n) + "é"), false, "latin tail " + n);
  check(cls.test(pad(n) + "日"), false, "wide tail " + n);
  check(cls.test(pad(n) + "日&"), true, "wide match " + n);
  check(cls.test(pad(n >> 1) + opaque("") + pad(n - (n >> 1)) + "`"), true, "rope " + n);
  check(cls.test((pad(n) + "&" + pad(3)).slice(1)), n > 0, "slice " + n);
}
check(cls.test("long literal subject without any of the characters at all, well past sixty-four units"), false, "static subject");
check(cls.test("long literal subject with an = sign, well past sixty-four units of plain text here"), true, "static subject match");
check(/[\x7f?]/.test(pad(100) + "\x7f"), true, "bit 63 and 127");
check(/[?]/.test(pad(100) + "\x7f"), false, "bit 127 only");
check(/[?]/.test(pad(100) + "?"), true, "bit 63");
check(/[A]/.test(pad(100) + "Ł"), false, "high byte aliasing");

// Global functional replace reports offsets up to 255 units.
const escape = s => s.replace(/[&<>]/g, c => "&#" + c.charCodeAt(0) + ";");
for (const n of [0, 1, 64, 200, 252, 253, 254, 255, 256, 300]) {
  check(escape(pad(n)), pad(n), "replace none " + n);
  check(escape(pad(n) + "<"), pad(n) + "&#60;", "replace one " + n);
  check(escape("&" + pad(n) + ">"), "&#38;" + pad(n) + "&#62;", "replace two " + n);
  check(escape("&" + pad(n) + "><"), "&#38;" + pad(n) + "&#62;&#60;", "replace three " + n);
  const re = /[&<>]/g;
  re.lastIndex = 5;
  check(pad(n).replace(re, ""), pad(n), "replace lastIndex " + n);
  check(re.lastIndex, 0, "replace resets lastIndex " + n);
}

// Subject staging into the engine: one-byte, two-byte and literal subjects,
// with global, sticky and unicode flags and lastIndex.
for (const n of [0, 1, 7, 8, 9, 15, 16, 17, 255, 256, 4096, 65536]) {
  const one = pad(n) + "abécd";
  const two = pad(n) + "ab日cd😀";
  check(/b.c/.exec(one).index, n + 1, "exec one-byte " + n);
  check(/b.c/.exec(two).index, n + 1, "exec two-byte " + n);
  check(/éc/.exec(one)[0], "éc", "latin unit " + n);
  check(/😀/u.exec(two).index, n + 5, "unicode " + n);
  check(/./gu.exec(two.slice(n + 5))[0], "😀", "unicode pair " + n);
  const g = /[a-d]/g;
  g.lastIndex = n;
  check(g.exec(two).index, n, "global lastIndex " + n);
  check(g.lastIndex, n + 1, "global advances " + n);
  const y = /x*a/y;
  check(y.test(one), true, "sticky " + n);
  check(y.lastIndex, n + 1, "sticky lastIndex " + n);
  check(y.test(one), false, "sticky fails at b " + n);
  check(one.split(/é/).join("|"), pad(n) + "ab|cd", "split one-byte " + n);
  check(two.split(/\r\n?|\n/).length, 1, "split no line " + n);
  check((two + "\r\n" + one + "\n" + two).split(/\r\n?|\n/).join("|"), two + "|" + one + "|" + two, "split lines " + n);
}
let rope = "";
for (let i = 0; i < 50; i++) rope += "line " + i + (i % 3 ? "\n" : "\r\n");
check(rope.split(/\r\n?|\n/).length, 51, "rope lines");
check(rope.match(/line 4\d/g).join(","), "line 40,line 41,line 42,line 43,line 44,line 45,line 46,line 47,line 48,line 49", "rope match");
check("é".repeat(300).replace(/é/g, "e"), "e".repeat(300), "latin replace");
check("".replace(/x/g, "y"), "", "empty subject");
