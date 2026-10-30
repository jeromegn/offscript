// Annex B.1.1 and B.1.2: a sloppy script may use legacy octal escapes and
// literals, \8 and \9, and decimals with leading zeros (Octane's
// earley-boyer has 80 escapes such as "\034"). The CLI's TypeScript front
// end rejected them; src/modules.rs has the front-end regression.
function same(actual, expected, what) {
  if (actual !== expected) throw new Error(what + ": " + actual + " !== " + expected);
}
function codes(text) {
  var out = [];
  for (var i = 0; i < text.length; i++) out.push(text.charCodeAt(i));
  return out.join(",");
}
same(codes("\034\0\1\12\101\400\8\9\08\377\0012"), "28,0,1,10,65,32,48,56,57,0,56,255,1,50", "escapes");
same(codes('\7\77\777'), "7,63,63,55", "longest octal escape");
same(0777, 511, "octal literal");
same(00, 0, "zero octal literal");
same(08, 8, "leading-zero decimal");
same(019, 19, "leading-zero decimal with 9");
same(09.5, 9.5, "leading-zero decimal fraction");
same(0777 .toString(8), "777", "octal literal member access");
same({ 010: "eight" }[8], "eight", "octal literal property name");
same(String.raw`\x`.length, 2, "raw template");
var html = 1; <!-- an HTML-like comment
--> another one at the start of a line
same(html, 1, "HTML-like comments");
