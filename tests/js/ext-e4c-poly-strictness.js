// One call site whose two targets differ in strictness: each keeps its own
// receiver conversion and `this`, before and after tier-up.
function psSloppyThis() { return this === globalThis ? 'global' : typeof this; }
function psStrictThis() { 'use strict'; return this === undefined ? 'undefined' : typeof this; }
function psSloppyArgs(a) { arguments[0] = 9; return a; }
function psStrictArgs(a) { 'use strict'; arguments[0] = 9; return a; }
function psBare(f) { return f(); }
function psOne(f, x) { return f(x); }
function psOn(o, f) { o.m = f; return o.m(); }
var psCounts = {};
for (var r = 0; r < 4000; r++) {
  var k = psBare((r & 1) ? psSloppyThis : psStrictThis);
  psCounts[k] = (psCounts[k] || 0) + 1;
}
console.log('bare this', JSON.stringify(psCounts));
var psArgs = 0;
for (var r = 0; r < 4000; r++) psArgs += psOne((r & 1) ? psSloppyArgs : psStrictArgs, 1);
console.log('arguments aliasing', psArgs);
var psOwner = {}, psOn1 = '';
for (var r = 0; r < 3000; r++) { var v = psOn(psOwner, (r & 1) ? psSloppyThis : psStrictThis); if (r > 2997) psOn1 += v + ' '; }
console.log('method this', psOn1);
var psStrictCaller = (function () {
  'use strict';
  return function (f) { return f(); };
})();
var psFromStrict = '';
for (var r = 0; r < 3000; r++) { var v = psStrictCaller((r & 1) ? psSloppyThis : psStrictThis); if (r > 2997) psFromStrict += v + ' '; }
console.log('strict caller', psFromStrict);
// Primitive receivers: sloppy boxes, strict keeps the primitive.
function psSloppyType() { return typeof this; }
function psStrictType() { 'use strict'; return typeof this; }
function psCallOn(f, v) { return f.call(v); }
var psTypes = '';
for (var r = 0; r < 3000; r++) { var t = psCallOn((r & 1) ? psSloppyType : psStrictType, 5); if (r > 2997) psTypes += t + ' '; }
console.log('primitive this', psTypes);
// Arrows keep their lexical receiver through a bimorphic site.
var psArrowOwner = { v: 'lexical', make: function () { return () => this.v; } };
var psArrow = psArrowOwner.make();
function psPlain() { return 'plain'; }
var psArrows = '';
for (var r = 0; r < 3000; r++) { var t = psBare((r & 1) ? psArrow : psPlain); if (r > 2997) psArrows += t + ' '; }
console.log('arrows', psArrows);
