// Mixed source encodings must preserve reflection through interpretation and promotion.
function ascii(a) { return a + 1; }
/* 😀 */function astral(a) { return a + 2; }
function crlf(a) {
  return a + 3;
}
function carriage(a) {  return a + 4;}
function separators(a) {   return a + 5; }
var functions = [ascii, astral, crlf, carriage, separators];
var expected = [
  "function ascii(a) { return a + 1; }",
  "function astral(a) { return a + 2; }",
  "function crlf(a) {\r\n  return a + 3;\r\n}",
  "function carriage(a) {\r  return a + 4;\r}",
  "function separators(a) {\u2028  return a + 5;\u2029}"
];
for (var round = 0; round < 4; round++) {
  for (var i = 0; i < functions.length; i++) {
    if (functions[i](10) !== 11 + i) throw new Error("call " + i);
    if (functions[i].toString() !== expected[i]) throw new Error("source " + i);
  }
}
print("source positions ok");
