// Function.prototype.call's scalar entry (src/call_arguments.rs) gives the target
// exactly the call fs_call_explicit would: receiver, arguments, errors.
function check(a, e, l) { if (a !== e) throw new Error(l + ': ' + a + ' !== ' + e); }
var g = this;
function sloppy(a, b) { return [this, a, b, arguments.length]; }
function strict(a, b) { 'use strict'; return [this, a, b]; }
function plainSloppy(a) { return this; }
function plainStrict(a) { 'use strict'; return this; }
check(plainSloppy.call(), g, 'no args sloppy');
check(plainStrict.call(), undefined, 'no args strict');
check(plainStrict.call(null), null, 'null strict');
check(plainSloppy.call(null), g, 'null sloppy');
check(typeof plainSloppy.call(5), 'object', 'boxed');
check(plainStrict.call(5), 5, 'unboxed');
var r = sloppy.call(1, 2, 3); check(r[1] + r[2] + r[3], 7, 'args');
r = sloppy.call(1, 2, 3, 4, 5, 6); check(r[3], 5, 'many args');
r = strict.call('x', 'y'); check(r[0] + r[1] + r[2], 'xyundefined', 'strict args');
var arrow = (function () { 'use strict'; return (a) => [this, a]; }).call('captured');
check(arrow.call('other', 1)[0], 'captured', 'arrow receiver');
var bound = plainStrict.bind('b'); check(bound.call('c'), 'b', 'bound');
try { Function.prototype.call.call({}); throw 0; } catch (e) { check(e instanceof TypeError && e.message, 'call target is not callable', 'not callable'); }
var c = Function.prototype.call; try { c(); throw 0; } catch (e) { check(e instanceof TypeError, true, 'detached'); }
check(Math.max.call(null, 1, 5, 3), 5, 'builtin');
check(Array.prototype.slice.call([1, 2, 3], 1).join(), '2,3', 'slice');
check(Object.prototype.hasOwnProperty.call({ a: 1 }, 'a'), true, 'hasOwnProperty');
var p = new Proxy(function (a) { return a * 2; }, {}); check(p.call(null, 4), 8, 'proxy');
check(Function.prototype.call.call(plainStrict, 'z'), 'z', 'call.call');
function Ctor(v) { this.v = v; } var o = {}; Ctor.call(o, 3); check(o.v, 3, 'ctor call');
print('call ok');
