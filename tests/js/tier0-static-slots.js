// Interpreted reads and writes at static slots (docs/variable-slots.md):
// every shape of Scope a function opens, read and written many times so
// the static path, not only the first execution, runs.
var log = [];
function out() { log.push(Array.prototype.join.call(arguments, ' ')); }
function times(n, f) { var r; for (var i = 0; i < n; i++) r = f(i); return r; }

// Sloppy-mode function declarations in blocks, and their var copies.
function blockFunctions(flag) {
  var before = typeof inner;
  if (flag) { function inner() { return 'in-block'; } var seen = inner(); }
  var after = typeof inner === 'function' ? inner() : typeof inner;
  { function second() { return 2; } }
  return [before, seen, after, second()].join(',');
}
out('block-functions', times(5, function (i) { return blockFunctions(i % 2 === 0); }), blockFunctions(false));

// var redeclared in nested blocks and in catch clauses.
function redeclared() {
  var v = 1;
  { var v = 2; { var v = v + 1; } }
  try { throw 10; } catch (v) { var v = v + 5; var w = v; }
  var keep = function () { return v; };
  return [v, w, keep()].join(',');
}
out('redeclared', times(5, redeclared));

// Parameters shadowed by var and by inner function declarations.
function shadowParams(a, b, c) {
  var a;
  var b = b * 2;
  function c() { return 'fn'; }
  var get = function () { return [a, b, typeof c].join(','); };
  a = a + 1;
  return get();
}
out('params', times(5, function (i) { return shadowParams(i, 10, 20); }));

// Default-parameter scopes, including closures over parameters.
function defaults(x, f = function () { return x; }, y = x + 1) {
  var x = 'body';
  return [f(), y, x].join(',');
}
out('defaults', times(5, function (i) { return defaults(i); }));

// A named function expression's own name binding.
var named = function fact(n) { return n <= 1 ? 1 : n * fact(n - 1); };
var renamed = named; named = null;
var selfWrite = function self() { 'use strict'; try { self = 1; } catch (e) { return e.constructor.name + typeof self; } };
out('named', times(5, function () { return renamed(5); }), selfWrite());

// Class bodies and static blocks.
function classes(seed) {
  let counter = seed;
  class Point {
    static origin = counter;
    static { counter += 100; this.fromBlock = counter; }
    constructor(v) { this.v = v + counter; }
    get double() { return this.v * 2 + Point.origin; }
    static make() { return new Point(counter++); }
  }
  var p = Point.make();
  return [Point.origin, Point.fromBlock, p.v, p.double, counter].join(',');
}
out('classes', times(5, classes));

// Per-iteration for (let ...) closures with mutation in the update.
function perIteration() {
  var fs = [];
  for (let i = 0, j = 10; i < 4; i++, j += fs.length) {
    fs.push(function () { return i + ':' + j; });
    if (i === 2) { i++; }
  }
  return fs.map(function (f) { return f(); }).join(',');
}
out('for-let', times(5, perIteration));

// switch-case lexical scopes.
function switches(k) {
  var r = [];
  switch (k) {
    case 0: let a = 'zero'; r.push(function () { return a; });
    case 1: { let a = 'one'; r.push(function () { return a; }); break; }
    default: const d = 'other' + k; r.push(() => d);
  }
  return r.map(function (f) { return f(); }).join(',');
}
out('switch', [0, 1, 2].map(function (k) { return times(3, function () { return switches(k); }); }).join('|'));

// Labelled blocks with break and continue.
function labels() {
  var r = [];
  outer: for (let i = 0; i < 3; i++) {
    inner: { let x = i * 10; if (i === 1) break inner; r.push(() => x); }
    for (let j = 0; j < 3; j++) { if (j === 1) continue outer; r.push(() => i + '/' + j); }
  }
  return r.map(function (f) { return f(); }).join(',');
}
out('labels', times(5, labels));

// try / finally around writes.
function finallies() {
  var state = 'start', log2 = [];
  function step(v) { state = v; log2.push(v); }
  try { step('try'); throw new Error('x'); }
  catch (e) { let note = e.message; step('catch-' + note); }
  finally { const done = state + '-finally'; step(done); }
  return state + ':' + log2.length;
}
out('finally', times(5, finallies));

// Generators and async functions resuming across yields and awaits.
function* counterGen(start) {
  let n = start;
  const bump = () => ++n;
  while (n < start + 3) { var got = yield bump(); if (got) n += got; }
  return n;
}
var g = counterGen(1), steps = [];
for (var s = g.next(); !s.done; s = g.next(steps.length)) steps.push(s.value);
steps.push(s.value);
out('generator', steps.join(','));
async function awaiting(n) {
  let total = 0;
  var add = function (v) { total += v; return total; };
  for (let i = 0; i < n; i++) { const v = await i; add(v); }
  try { await Promise.reject(new Error('r')); } catch (e) { let m = e.message; add(m.length); }
  return total;
}

// Deep nesting, more than ten levels, mixing every Scope above.
function deep(seed) {
  var l1 = seed;
  return (function d2(a) {
    let l2 = a + 1;
    { const l3 = l2 + 1;
      return (function d4() {
        var l4 = l3 + 1;
        try { throw l4; } catch (l5) {
          for (let l6 = l5 + 1; l6 < l5 + 2; l6++) {
            switch (l6) { default: {
              let l7 = l6 + 1;
              class C8 { static get v() { return l7 + 1; } }
              return (() => {
                const l9 = C8.v + 1;
                return (function d10() {
                  let l10 = l9 + 1;
                  return (function d11(l11 = l10 + 1) {
                    var l12 = l11 + 1;
                    return [l1, l2, l3, l4, l5, l6, l7, C8.v, l9, l10, l11, l12].join('.');
                  })();
                })();
              })();
            } }
          }
        }
      })();
    }
  })(l1);
}
out('deep', times(5, deep));

awaiting(4).then(function (value) {
  out('async', value);
  console.log(log.join('\n'));
});
