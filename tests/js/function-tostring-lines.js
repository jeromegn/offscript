var a = function a1() { return 1; };
var b = function b1() {
  return 2;
};var c = () => 3; var d = class D { m() {
} };
var e = '😀'; var f = function f1(/*😀*/) {}; var g = { h() {} };
function eq(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + JSON.stringify(actual));
}
eq(a.toString(), 'function a1() { return 1; }', 'CRLF before a function');
eq(b.toString(), 'function b1() {\r\n  return 2;\r\n}', 'CRLF inside a function');
eq(c.toString(), '() => 3', 'lone CR before a function');
eq(d.toString(), 'class D { m() {\r\n} }', 'LS before a class, CRLF inside');
eq(f.toString(), 'function f1(/*😀*/) {}', 'astral character before a function and inside it');
eq(g.h.toString(), 'h() {\r}', 'method after astral characters on the same line');
