// Unbounded recursion throws a RangeError the program can catch, instead of
// exhausting the Wasm stack and killing the instance. Every case below must
// overflow, be caught, and leave the call depth intact for what follows.
function check(condition, label) {
  if (!condition) throw new Error(label);
}

function overflow(label, run) {
  var error;
  try {
    run();
  } catch (e) {
    error = e;
  }
  check(error instanceof RangeError, label + ': expected a RangeError, got ' + error);
  check(error.message === 'Maximum call stack size exceeded', label + ': message ' + error.message);
}

// The shape from the bug report.
var caught = false;
try { (function r() { r(); })(); } catch (e) { caught = e instanceof RangeError; }
check(caught, 'anonymous direct recursion');

overflow('direct', function () { (function recurse() { recurse(); })(); });
overflow('with arguments', function () { (function recurse(a, b, c) { recurse(a, b, c, 1); })(1, 2, 3); });
overflow('mutual', function () {
  function ping() { pong(); }
  function pong() { ping(); }
  ping();
});
overflow('three-way', function () {
  function a() { b(); } function b() { c(); } function c() { a(); }
  a();
});
overflow('method', function () {
  var o = { m() { return this.m() + 1; } };
  o.m();
});
overflow('arrow', function () { var f = () => f() + 1; f(); });
overflow('constructor', function () { function F() { new F(); } new F(); });
overflow('class constructor', function () { class C { constructor() { new C(); } } new C(); });
overflow('derived constructor', function () {
  class A { constructor() { new B(); } }
  class B extends A { constructor() { super(); } }
  new B();
});
overflow('static method', function () { class C { static m() { return C.m() + 1; } } C.m(); });
overflow('call', function () { function f() { f.call(null); } f(); });
overflow('apply', function () { function f() { f.apply(null, []); } f(); });
overflow('bind', function () { function f() { g(); } var g = f.bind(null); f(); });
overflow('Reflect.apply', function () { function f() { Reflect.apply(f, null, []); } f(); });
overflow('Reflect.construct', function () { function F() { Reflect.construct(F, []); } Reflect.construct(F, []); });
overflow('default parameter', function () { function f(x = f()) { return x; } f(); });
overflow('generator', function () { function* g() { yield* g(); } g().next(); });
overflow('tagged template', function () { function tag() { tag`x`; } tag`x`; });
overflow('recursion in a finally block', function () { function f() { try { } finally { f(); } } f(); });

// An overflow is an ordinary exception: it unwinds through finally blocks and
// is catchable at any level, and the code after the catch can recurse again.
var finalized = 0;
function withFinally(depth) {
  try {
    if (depth > 0) withFinally(depth - 1); else (function r() { r(); })();
  } finally {
    finalized++;
  }
}
overflow('finally unwinding', function () { withFinally(5); });
check(finalized === 6, 'every finally ran: ' + finalized);

function depthReached() {
  var depth = 0;
  try {
    (function r() { depth++; r(); })();
  } catch (e) {
    check(e instanceof RangeError, 'depth probe');
  }
  return depth;
}
var first = depthReached();
check(first > 100, 'a useful depth is available: ' + first);
for (var i = 0; i < 50; i++) {
  check(depthReached() === first, 'the depth is the same after ' + i + ' overflows');
}

function sum(n) { return n === 0 ? 0 : n + sum(n - 1); }
check(sum(500) === 125250, 'ordinary deep recursion still works');

print('stack overflow recursion ok');
