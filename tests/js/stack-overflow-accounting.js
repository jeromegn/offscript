// The call depth is accounted for exactly: exceptions, generator and async
// resumption, callbacks and many overflows must neither lose nor leak levels.
// Each section throws far more times than the limit allows nested calls, so a
// leaked level per exception would make later, ordinary calls overflow.
function check(condition, label) {
  if (!condition) throw new Error(label);
}

// How many calls can nest from here, as a number to compare across sections.
function capacity() {
  var depth = 0;
  try {
    (function r() { depth++; r(); })();
  } catch (e) {
    check(e instanceof RangeError, 'capacity probe: ' + e);
  }
  return depth;
}
// Both are measured from the same depth: a function called at the top level.
function measure() { return capacity(); }
function firstMeasurement() { return measure(); }
var baseline = firstMeasurement();
check(baseline > 500, 'baseline capacity: ' + baseline);
function unchanged(label) {
  var now = measure();
  check(now === baseline, label + ': capacity ' + now + ' differs from ' + baseline);
}

// Exceptions thrown from several levels down and caught in the same frame.
function thrower(depth) { if (depth === 0) throw new Error('x'); thrower(depth - 1); }
var caught = 0;
for (var i = 0; i < 20000; i++) {
  try { thrower(5); } catch (e) { caught++; }
}
check(caught === 20000, 'caught every exception');
unchanged('thrown and caught in a loop');

// Thrown by getters, setters, conversions and callbacks.
var source = {
  get g() { throw new Error('getter'); },
  set s(v) { throw new Error('setter'); },
  toString() { throw new Error('toString'); },
  valueOf() { throw new Error('valueOf'); },
};
var proxy = new Proxy({}, { get() { throw new Error('trap'); } });
for (var i = 0; i < 5000; i++) {
  try { source.g; } catch (e) { }
  try { source.s = 1; } catch (e) { }
  try { '' + source; } catch (e) { }
  try { +source; } catch (e) { }
  try { proxy.x; } catch (e) { }
  try { [1].forEach(function () { throw new Error('callback'); }); } catch (e) { }
  try { [2, 1].sort(function () { throw new Error('comparator'); }); } catch (e) { }
  try { JSON.stringify({ toJSON() { throw new Error('toJSON'); } }); } catch (e) { }
}
unchanged('thrown by the runtime and callbacks');

// Overflow itself, many times, from different depths and call shapes.
for (var i = 0; i < 300; i++) {
  try { (function r() { r(); })(); } catch (e) { }
  try { var o = { get x() { return this.x; } }; o.x; } catch (e) { }
  try { var p = new Proxy({}, { get(t, k, r) { return r[k]; } }); p.x; } catch (e) { }
}
unchanged('after repeated overflows');

// A finally block that returns, or throws, replaces the completion.
function finallyReturns() { try { thrower(3); } finally { return 'returned'; } }
for (var i = 0; i < 5000; i++) check(finallyReturns() === 'returned', 'finally return');
function finallyThrows() { try { thrower(3); } finally { throw new Error('replaced'); } }
for (var i = 0; i < 5000; i++) { try { finallyThrows(); } catch (e) { } }
unchanged('finally blocks');

// Generators resume at whatever depth the caller is at.
function* counter() { for (var i = 0; ; i++) yield i; }
function resumeAtDepth(it, depth) { return depth === 0 ? it.next().value : resumeAtDepth(it, depth - 1); }
var it = counter();
var total = 0;
for (var i = 0; i < 200; i++) total += resumeAtDepth(it, i % 20) >= 0 ? 1 : 0;
check(total === 200, 'generator resumed at different depths');
function* failing() { yield 1; throw new Error('in generator'); }
for (var i = 0; i < 5000; i++) {
  var g = failing();
  g.next();
  try { g.next(); } catch (e) { }
  var h = counter();
  h.next();
  h.return(1);
  h = counter();
  h.next();
  try { h.throw(new Error('thrown in')); } catch (e) { }
}
unchanged('generators');
function* recursive(n) { if (n > 0) yield* recursive(n - 1); yield n; }
check([...recursive(100)].length === 101, 'yield* nests');
var nestedGenerators = 0;
try { (function* g() { yield* g(); })().next(); } catch (e) { nestedGenerators = e instanceof RangeError ? 1 : 2; }
check(nestedGenerators === 1, 'unbounded yield*');
unchanged('generator overflow');

// Async functions: continuations run from the job queue, at the shallowest
// depth, whatever depth started them.
var results = [];
async function deep(n) {
  if (n === 0) { await null; return 'bottom'; }
  return await deep(n - 1);
}
async function failsAfterAwait() { await null; throw new Error('late'); }
async function main() {
  results.push(await deep(300));
  // Continuations run from the job queue, so compare with a measurement taken
  // from the same place rather than with the top-level baseline.
  var insideJob = measure();
  check(insideJob > 500, 'capacity inside a job: ' + insideJob);
  for (var i = 0; i < 2000; i++) {
    try { await failsAfterAwait(); } catch (e) { }
  }
  var overflowed = false;
  async function forever() { await forever(); }
  try { await forever(); } catch (e) { overflowed = e instanceof RangeError; }
  results.push(overflowed);
  results.push(measure() === insideJob);
}
main().then(function () { results.push('done'); });
__fsDrain();
check(results.join() === 'bottom,true,true,done', 'async: ' + results.join());

// Promise jobs that throw do not leak depth either.
var rejected = 0;
for (var i = 0; i < 3000; i++) {
  Promise.resolve(i).then(function () { throw new Error('job'); }).catch(function () { rejected++; });
}
__fsDrain();
check(rejected === 3000, 'promise jobs: ' + rejected);
unchanged('promise jobs');

unchanged('end');

print('stack overflow accounting ok');
