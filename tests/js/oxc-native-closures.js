function eq(a, b) { if (a !== b) throw new Error(a + ' !== ' + b); }
function counter(a) { let x = a; return function (n) { x += n; return x; }; }
function blocks(out) {
  let x = 1;
  { let x = 2; out.push(() => x++); }
  { const x = 3; out.push(() => x); }
  out.push(() => x);
  return x;
}
function iterations(out) {
  for (let i = 0; i < 3; i++) { out.push(() => i++); }
}
function headAndUpdate(out) {
  for (let i = (out.push(() => i), 0); i < 2; (out.push(() => i), i++)) {
    out.push(() => i);
  }
}
function declaration(a) {
  var before = f();
  let x = a;
  function f() { return a + 1; }
  function g(n) { x += n; return x; }
  return function (n) { return before + ':' + g(n); };
}
function argumentsArrow(a) { return () => { arguments[0]++; return a; }; }
function receiver() { return () => () => this.value; }
function named() { return function self(n) { if (n) return self(n - 1); return self.name; }; }
function namedBindings() { let inferred = () => 1; var assigned; assigned = function () {}; return inferred.name + ':' + assigned.name; }
function escapedConst() { const x = 1; return () => x++; }
function preinit(out) { out.push(() => x); return 1; let x; }
function sourceText() { /* 🚀 */ return function spaced (a, b) { return a + b; }; }
function checkThrow(f, type) {
  try { f(); } catch (e) { eq(e instanceof type, true); return; }
  throw new Error('expected throw');
}
var old = counter(10);
var method = { value: 37, receiver: receiver };
for (var r = 0; r < 4; r++) {
  var next = counter(2); eq(next(3), 5); eq(next(4), 9);
  eq(old(1), 11 + r);
  var out = []; eq(blocks(out), 1); eq(out[0](), 2); eq(out[0](), 3); eq(out[1](), 3); eq(out[2](), 1);
  out = []; iterations(out); eq(out[0](), 0); eq(out[1](), 1); eq(out[2](), 2); eq(out[0](), 1);
  out = []; headAndUpdate(out); eq(out.map(f => f()).join(':'), '0:0:1:1:2');
  var d = declaration(5); eq(d(1), '6:6'); eq(d(2), '6:8');
  var a = argumentsArrow(8); eq(a(), 9); eq(a(), 10);
  var arrow = method.receiver(); eq(arrow.call({ value: 99 })(), 37);
  eq(Object.hasOwn(arrow, 'prototype'), false);
  eq(named()(3), 'self'); eq(namedBindings(), 'inferred:assigned');
  checkThrow(escapedConst(), TypeError);
  out = []; preinit(out); checkThrow(out[0], ReferenceError);
  var text = sourceText(); eq(text.length, 2); eq(text.name, 'spaced');
  eq(text.toString(), 'function spaced (a, b) { return a + b; }');
}
print('oxc native closures ok');
