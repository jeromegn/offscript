// Calls of functions that cannot observe the execution-context protocol skip
// it (src/call_protocol.rs). Everything the protocol provides must still hold
// for the caller and for callees that do observe it.
function check(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + String(actual) + ' !== ' + String(expected));
}
var global = this;

// Receivers of sloppy and strict callees.
function sloppyThis() { return this; }
function strictThis() { 'use strict'; return this; }
function sloppyType() { return typeof this; }
function strictType() { 'use strict'; return typeof this; }
check(sloppyThis(), global, 'sloppy nullish receiver');
check(strictThis(), undefined, 'strict nullish receiver');
String.prototype.sloppyType = sloppyType;
String.prototype.strictType = strictType;
Number.prototype.sloppyType = sloppyType;
check('abc'.sloppyType(), 'object', 'sloppy primitive receiver is boxed');
check('abc'.strictType(), 'string', 'strict primitive receiver');
check((5).sloppyType(), 'object', 'sloppy number receiver is boxed');
var holder = { f: sloppyThis, g: strictThis };
check(holder.f(), holder, 'sloppy method receiver');
check(holder.g(), holder, 'strict method receiver');
var detached = holder.f;
check(detached(), global, 'detached sloppy method');
var arrow = (function () { return () => this; }).call(holder);
check(arrow(), holder, 'arrow keeps its receiver');
check(arrow.call(5), holder, 'arrow ignores call receiver');

// Strictness follows each function, across calls in both directions and
// across exceptions.
function sloppyAssign() { undeclaredBySloppyCallee = 1; return 'assigned'; }
function strictAssign() { 'use strict'; undeclaredByStrictCallee = 1; }
function strictCallsSloppy() { 'use strict'; return sloppyAssign(); }
check(strictCallsSloppy(), 'assigned', 'sloppy callee of a strict caller');
var threw = false;
try { strictAssign(); } catch (e) { threw = e instanceof ReferenceError; }
check(threw, true, 'strict callee of a sloppy caller');
function thrower(value) { throw value; }
function strictThrower(value) { 'use strict'; throw value; }
for (var i = 0; i < 3; i++) {
  try { strictThrower(i); } catch (e) { check(e, i, 'strict throw'); }
  undeclaredAfterStrictThrow = i;
  try { thrower(i); } catch (e) { check(e, i, 'sloppy throw'); }
  undeclaredAfterSloppyThrow = i;
}
check(undeclaredAfterStrictThrow, 2, 'sloppy code stays sloppy after a strict callee throws');
function strictCatches() {
  'use strict';
  try { thrower(1); } catch (e) {}
  try { undeclaredInStrictCatch = 1; } catch (e) { return e instanceof ReferenceError; }
  return false;
}
check(strictCatches(), true, 'strict code stays strict after a sloppy callee throws');

// The caller's arguments, new.target, super and generator state survive
// calls of plain functions, including ones that throw.
function plain(x) { return x + 1; }
function usesArguments(a, b) {
  var first = plain(a);
  try { thrower(0); } catch (e) {}
  return first + arguments.length + arguments[1];
}
check(usesArguments(1, 10), 2 + 2 + 10, 'arguments after plain calls');
function NewTarget() {
  plain(1);
  try { thrower(0); } catch (e) {}
  this.target = new.target;
}
check(new NewTarget().target, NewTarget, 'new.target after plain calls');
check((function () { plain(1); return new.target; })(), undefined, 'new.target of a call');
var base = { name() { return 'base'; } };
var derived = {
  __proto__: base,
  name() {
    plain(1);
    try { thrower(0); } catch (e) {}
    return 'derived ' + super.name();
  },
};
check(derived.name(), 'derived base', 'super after plain calls');
class A { who() { return 'A'; } }
class B extends A {
  who() { plain(2); return 'B' + super.who(); }
  arrowSuper() { plain(3); return (() => { plain(4); return super.who(); })(); }
}
check(new B().who(), 'BA', 'class super after a plain call');
check(new B().arrowSuper(), 'A', 'arrow super after plain calls');
function* generator(n) {
  for (var i = 0; i < n; i++) { plain(i); yield plain(i); }
}
var values = [];
for (var value of generator(3)) values.push(value);
check(values.join(), '1,2,3', 'generator calling plain functions');
function* generatorFactory() { yield plain(0); }
check(generatorFactory().next().value, 1, 'generator created after plain calls');

// Constructors, recursion, closures and callbacks.
function Point(x, y) { this.x = x; this.y = y; }
Point.prototype.sum = function () { return this.x + this.y; };
check(new Point(2, 3).sum(), 5, 'plain constructor and method');
function fib(n) { return n < 2 ? n : fib(n - 1) + fib(n - 2); }
check(fib(15), 610, 'recursive plain function');
function counter() { var count = 0; return function () { return ++count; }; }
var next = counter();
next(); next();
check(next(), 3, 'plain closure');
check([1, 2, 3].map(plain).join(), '2,3,4', 'plain callback');
check([3, 1, 2].sort(function (a, b) { return a - b; }).join(), '1,2,3', 'plain comparator');
var bound = sloppyThis.bind(holder);
check(bound(), holder, 'bound plain function');
check(Reflect.apply(sloppyThis, holder, []), holder, 'Reflect.apply');
check(sloppyThis.call(undefined), global, 'call with undefined receiver');
check(typeof sloppyThis.call(1), 'object', 'call with a primitive receiver');
var proxy = new Proxy(plain, { apply(target, self, args) { return target(args[0]) * 10; } });
check(proxy(1), 20, 'proxy apply of a plain function');
var getter = { get value() { return plain(41); } };
check(getter.value, 42, 'plain getter body');

// Function creation inside plain functions keeps each function's own
// strictness.
function makeSloppy() { return function () { return this; }; }
function makeStrict() { 'use strict'; return function () { return this; }; }
check(makeSloppy()(), global, 'closure of a sloppy function');
check(makeStrict()(), undefined, 'closure of a strict function');
check(plain.toString(), 'function plain(x) { return x + 1; }', 'source text');
print('call protocol fast path ok');
