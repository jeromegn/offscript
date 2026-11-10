// Promoted bodies resolve builtins and globals from the global environment
// once every name their interpreted parents bind is known, including names
// the program shares with the runtime's own code (docs/variable-slots.md).
// Each function runs often enough to be promoted at low thresholds.
var out = [];
function hot(f, n) { var r; for (var i = 0; i < (n || 300); i++) r = f(i); return r; }

// The prelude's pattern: a closure over `s` (a name the runtime also uses)
// calling Math.imul, created by a parent that stays interpreted.
var rng = (function (seed) {
  var s = seed >>> 0;
  return function () { s = (Math.imul(s, 1664525) + 1013904223) >>> 0; return s % 1000; };
})(7);
out.push('rng ' + hot(rng));

// Captures named like runtime-internal names and like builtins.
var calendar = (function () {
  var DAY = 86400000, Math = { floor: function (x) { return 'shadow' + (x | 0); } };
  var zzUniqueProgramName = 3;
  return function (t) { return Math.floor(t / DAY) + ':' + zzUniqueProgramName + ':' + JSON.stringify([t % 2]); };
})();
out.push('captured ' + hot(function (i) { return calendar(i * 86400000); }));

// Deeper shadowing, and a parameter named like a builtin.
function deep() {
  var Array = function () { return 'mine'; };
  return function () { return (function () { return (function () { return Array() + typeof Object.keys; })(); })(); };
}
var deepRead = deep();
out.push('deep ' + hot(deepRead));
function param(Math, Number) { return Math.max(1, 2) + ':' + Number; }
out.push('param ' + hot(function (i) { return param({ max: function () { return 'p'; } }, i); }));

// Globals redefined after the readers were promoted.
function readMath(x) { return typeof Math === 'undefined' ? 'gone' : Math.abs(-x); }
function readLater() { return typeof laterVar + ':' + laterVar; }
out.push('before ' + hot(readMath) + ' ' + hot(readLater));
var realMath = Math;
globalThis.Math = { abs: function () { return 'replaced'; } };
out.push('replaced ' + hot(readMath));
delete globalThis.Math;
out.push('deleted ' + hot(readMath));
globalThis.Math = realMath;
Object.defineProperty(globalThis, 'Math', { get: function () { return { abs: function () { return 'getter'; } }; }, configurable: true });
out.push('getter ' + hot(readMath));
Object.defineProperty(globalThis, 'Math', { value: realMath, writable: true, configurable: true });
out.push('restored ' + hot(readMath));
var laterVar = 'declared';
out.push('later ' + hot(readLater));

// A second script redefining a global function promoted callers call.
function helper() { return 'first'; }
function callHelper() { return helper(); }
var first = hot(callHelper);
var indirect = globalThis.eval, second = 'skipped';
if (typeof indirect === 'function') {
  try { indirect('function helper() { return "second"; }'); second = hot(callHelper); } catch (e) { second = 'skipped'; }
}
out.push('script ' + first + ' ' + (second === 'first' ? 'stale' : 'ok'));

console.log(out.join('\n'));
