// Interpreted variable sites cache where they found their binding
// (docs/variable-slots.md): closures over per-iteration bindings, TDZ,
// shared captures, suspension, globals redefined after a site cached them,
// and shadowing at several depths. Each function runs many times so the
// cached path, not only the first lookup, is exercised.
var log = [];
function out() { log.push(Array.prototype.join.call(arguments, ' ')); }
function times(n, f) { var r; for (var i = 0; i < n; i++) r = f(i); return r; }

// for (let ...) closures: each iteration's copy.
out('loop', times(30, function () {
  var fs = [];
  for (let i = 0; i < 4; i++) {
    let twice = i * 2;
    fs.push(function () { return i + ':' + twice; });
    if (i === 1) continue;
    twice += 100;
  }
  return fs.map(function (f) { return f(); }).join(',');
}));

// TDZ through a cached site: the same site reads before and after
// initialization on alternate calls.
function tdz(early) {
  var read = function () { return value; };
  var seen;
  if (early) { try { seen = read(); } catch (e) { seen = e.constructor.name; } }
  let value = 'set';
  return (seen || '') + '/' + read();
}
var tdzSeen = [];
for (var t = 0; t < 20; t++) tdzSeen.push(tdz(t % 2 === 0));
out('tdz', tdzSeen.slice(16).join(','));
function constWrite() {
  const fixed = 1;
  var bump = function () { fixed = 2; };
  try { bump(); return 'no error'; } catch (e) { return e.constructor.name + ':' + fixed; }
}
out('const', times(10, constWrite));
function tdzWrite() {
  var set = function () { early = 5; };
  try { set(); } catch (e) { return e.constructor.name; }
  let early;
  return 'no error';
}
out('tdz-write', times(10, tdzWrite));

// A captured variable written by the inner and the outer function.
function counter() {
  var count = 0;
  function inc(by) { count += by; return count; }
  for (var k = 0; k < 5; k++) { inc(1); count *= 2; }
  return inc(0) + ',' + count;
}
out('shared', times(10, counter));

// Closures outliving their scope, each with its own environment.
function make(start) {
  var value = start;
  return { get: function () { return value; }, set: function (v) { value = v; } };
}
var boxes = [];
for (var b = 0; b < 20; b++) boxes.push(make(b));
boxes[3].set('three');
out('outlive', boxes.map(function (box) { return box.get(); }).slice(0, 5).join(','), boxes[19].get());

// Generators and async functions keep captured variables across suspension.
function* gen(limit) {
  let total = 0;
  var add = function (x) { total += x; return total; };
  for (let i = 0; i < limit; i++) {
    const got = yield add(i);
    if (got) total += got;
  }
  return total;
}
var it = gen(4), steps = [];
for (var s = it.next(); !s.done; s = it.next(10)) steps.push(s.value);
steps.push(s.value);
out('generator', steps.join(','));
async function later(n) {
  let acc = [];
  var push = function (x) { acc.push(x); return acc.length; };
  for (let i = 0; i < n; i++) { push(await i); }
  return acc.join('');
}

// Shadowing at several depths, with the same names in every scope.
var name = 'global';
function depth1() {
  var name = 'one';
  var r = [name];
  function depth2() {
    let name = 'two';
    r.push(name);
    {
      const name = 'block';
      r.push(name);
      (function depth3() { r.push(name); })();
    }
    (function () { r.push(name); })();
  }
  depth2();
  (function () { r.push(name); })();
  return r.join(',');
}
out('shadow', times(10, depth1), name);
function catchShadow() {
  var e = 'outer';
  try { throw 'inner'; } catch (e) { var seen = e; (function () { seen += e; })(); }
  return seen + ',' + e;
}
out('catch', times(10, catchShadow));

// Globals: a site that read the global later sees redefinitions, deletion,
// getters and implicit globals.
var counterGlobal = 1;
function readGlobal() { return typeof counterGlobal === 'undefined' ? 'undefined' : counterGlobal; }
function readImplicit() { try { return implicitGlobal; } catch (e) { return e.constructor.name; } }
var seenGlobals = [];
seenGlobals.push(times(5, readGlobal), readImplicit());
globalThis.counterGlobal = 2;
seenGlobals.push(times(5, readGlobal));
(function () { implicitGlobal = 'made'; })();
seenGlobals.push(times(5, readImplicit));
Object.defineProperty(globalThis, 'implicitGlobal', { get: function () { return 'getter'; }, configurable: true });
seenGlobals.push(times(5, readImplicit));
delete globalThis.implicitGlobal;
seenGlobals.push(times(5, readImplicit), typeof undeclaredAnywhere);
out('globals', seenGlobals.join(','));

// A second script redeclaring a global var and function, when available.
function callGlobalFunction() { return typeof redeclared === 'function' ? redeclared() : redeclared; }
var redeclared = 'var';
var before = times(5, callGlobalFunction);
var indirect = globalThis.eval;
var redeclaration = 'skipped';
if (typeof indirect === 'function') {
  try {
    indirect('function redeclared() { return "function"; }');
    redeclaration = times(5, callGlobalFunction) === 'function' ? 'redeclared' : 'stale';
  } catch (e) { redeclaration = 'skipped'; }
}
out('script', before, redeclaration === 'stale' ? 'stale' : 'ok');

later(4).then(function (value) {
  out('async', value);
  console.log(log.join('\n'));
});
