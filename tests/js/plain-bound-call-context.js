function check(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + actual);
}
var receiver = {value: 7};
function Small(a, b) { return this.value + a + b; }
check(Small.bind(receiver, 1)(2), 10, 'small scalar forwarding');
check(Small.bind(receiver)(1, 2), 10, 'zero-prefix scalar forwarding');
function Sloppy(a, b, c, d, e) { return this.value + a + b + c + d + e; }
var bound = Sloppy.bind(receiver, 1);
check(bound(2, 3, 4, 5), 22, 'scalar forwarding');
check(bound(2, 3, 4, 5, 6), 22, 'generic forwarding');
check(bound.apply({value: 99}, [2, 3, 4, 5]), 22, 'apply receiver');
check(bound.call({value: 99}, 2, 3, 4, 5), 22, 'call receiver');
function strictCalls() { 'use strict'; return bound(2, 3, 4, 5); }
check(strictCalls(), 22, 'strict caller');
function Strict() { 'use strict'; return this; }
check(Strict.bind(17)(), 17, 'primitive strict receiver');
check(Strict.bind(null)(), null, 'null strict receiver');
check(Strict.bind(undefined)(), undefined, 'undefined strict receiver');
function SloppyThis() { return this; }
check(SloppyThis.bind(null)(), globalThis, 'null sloppy receiver');
check(SloppyThis.bind(undefined)(), globalThis, 'undefined sloppy receiver');
check(SloppyThis.bind(17)().valueOf(), 17, 'primitive sloppy receiver');
var arrow = (function () { return (a, b) => this.value + a + b; }).call(receiver);
check(arrow.bind({value: 100}, 2)(3), 12, 'arrow receiver');
var saved = [];
function Args(a) { saved.push(arguments); a = 90; return [arguments[0], arguments.length, arguments.callee]; }
var argsBound = Args.bind(receiver, 1);
var first = argsBound(2), second = argsBound(3);
check(first[0], 90, 'mapped target arguments');
check(first[1], 2, 'target actual count');
check(first[2], Args, 'target current function');
saved[0][1] = 100;
check(saved[1][1], 3, 'independent snapshots');
function Fail() { throw new RangeError('bound'); }
var fail = Fail.bind(receiver, 1), catches = 0;
for (var i = 0; i < 8; i++) {
  try { fail(); } catch (error) { catches += error instanceof RangeError; }
  check(bound(2, 3, 4, 5), 22, 'call after exception');
}
check(catches, 8, 'exception propagation');
function Recur(n) { if (n === 0) return 1; return recurse(n - 1); }
var recurse = Recur.bind(null), overflows = 0;
for (var i = 0; i < 3; i++) {
  try { recurse(100000); } catch (error) { overflows += error instanceof RangeError; }
  check(recurse(3), 1, 'budget restored after overflow');
}
check(overflows, 3, 'bounded recursion');
// Every recursive bound iteration consumes a wrapper and a target level,
// including configurations that keep the original JSArgs entries.
var directDepth = 0, boundDepth = 0;
function DirectDepth() { directDepth++; DirectDepth(); }
function BoundDepth() { boundDepth++; depthBound(); }
var depthBound = BoundDepth.bind(null, 1);
try { DirectDepth(); } catch (error) { check(error instanceof RangeError, true, 'direct capacity'); }
try { depthBound(); } catch (error) { check(error instanceof RangeError, true, 'bound capacity'); }
check(directDepth > boundDepth * 1.8 && directDepth < boundDepth * 2.2, true, 'wrapper consumes one level');
function Point(a, b) { this.value = a + b; this.target = new.target; }
var PointBound = Point.bind(receiver, 2);
check(new PointBound(3).value, 5, 'construction');
check(new PointBound(3).target, Point, 'construction new.target');
function Other() {}
var reflected = Reflect.construct(PointBound, [3], Other);
check(reflected.target, Other, 'reflected new.target');
check(Object.getPrototypeOf(reflected), Other.prototype, 'reflected prototype');
function Wide(a, b, c, d, e, f) { return a + b + c + d + e + f; }
check(Wide.bind(null, 1)(2, 3, 4, 5, 6), 21, 'wide fallback');
check(Wide.bind(null, 1, 2, 3, 4, 5)(6), 21, 'wide prefix');
console.log('plain bound call context ok');
