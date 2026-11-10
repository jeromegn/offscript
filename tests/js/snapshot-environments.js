// Functions whose loops save and restore their scope (a `continue` past a
// block scope, `for-in`), that declare classes, or that run static field
// initializers resolve their bindings to slots (docs/variable-slots.md).
// Their captures, TDZ, per-iteration copies and class scopes keep their
// semantics.
var log = [];
function out() { log.push(Array.prototype.join.call(arguments, ' ')); }

function walk(root) {
  var stack = [root], seen = [], count = 0;
  var visit = function (o) { seen.push(o); };
  while (stack.length) {
    var o = stack.pop();
    if (o === null || typeof o !== 'object') continue;
    if (seen.indexOf(o) >= 0) continue;
    visit(o); count++;
    for (var k in o) stack.push(o[k]);
  }
  return count + ':' + k + ':' + seen.length;
}
var shared = { leaf: 1 };
out('walk', walk({ a: { b: shared }, c: [shared, { d: null }] }));

function perIteration() {
  var fs = [], total = 0;
  for (let i = 0; i < 6; i++) {
    let doubled = i * 2;
    if (i % 2) { fs.push(() => i + ':' + doubled); continue; }
    for (var key in { p: 1 }) total += i;
    fs.push(() => key + i);
  }
  return fs.map(f => f()).join(',') + ' total=' + total;
}
out('per-iteration', perIteration());

function throwing() {
  var caught = [], step = 0;
  for (var round = 0; round < 3; round++) {
    try {
      for (let j = 0; j < 3; j++) {
        if (j === round) continue;
        for (var p in { x: 1 }) { if (j === 2) throw new Error('r' + round); }
        step++;
      }
    } catch (error) { caught.push(error.message); }
  }
  var after = function () { return step + '/' + caught.join(''); };
  return after();
}
out('throwing', throwing());

function classes() {
  var counter = 0, label = 'first';
  class Point {
    static created = counter;
    static #secret = 'hidden';
    #x;
    constructor(x) { this.#x = x; counter++; }
    get x() { return this.#x; }
    describe() { return label + ':' + this.#x + ':' + Point.name; }
    static reveal() { return Point.#secret; }
    static { this.fromBlock = label + counter; }
    static rename() { Point = 1; }
  }
  class Extra extends Point {}
  var make = function (x) { return new Point(x); };
  var a = make(1), b = new Extra(2);
  label = 'second';
  var renamed;
  try { Point.rename(); renamed = 'no error'; } catch (error) { renamed = error.constructor.name; }
  return [a.describe(), b.describe(), b.x, counter, Point.created, Point.reveal(),
    Point.fromBlock, renamed, typeof Extra, b instanceof Point].join(',');
}
out('classes', classes());

function classTdz() {
  var results = [];
  try { class A extends (results.push('heritage'), A) {} } catch (error) { results.push(error.constructor.name); }
  var Outer = 'outer';
  {
    try { new (class Outer2 extends Outer {})(); } catch (error) { results.push(error.constructor.name); }
  }
  let later = 'later';
  class Uses { static seen = later; method() { return later; } }
  later = 'changed';
  results.push(Uses.seen, new Uses().method());
  return results.join(',');
}
out('class-tdz', classTdz());

function anonymousClasses() {
  var base = 10;
  var made = [];
  for (var i = 0; i < 3; i++) {
    if (i === 1) continue;
    made.push(class { static v = base + i; static get w() { return base + i; } });
  }
  base = 20;
  return made.map(c => c.v + '/' + c.w).join(',');
}
out('anonymous', anonymousClasses());

function closuresOutlive() {
  var state = 0;
  class Counter { inc() { return ++state; } }
  var counters = [new Counter(), new Counter()];
  for (var name in { a: 1 }) {}
  return function () { counters[0].inc(); counters[1].inc(); return state + name; };
}
var keep = closuresOutlive();
keep();
out('outlive', keep());

function* suspended() {
  var seen = [];
  for (var k in { a: 1, b: 2, c: 3 }) {
    if (k === 'b') continue;
    seen.push(yield k);
  }
  class Inner { static all = seen.join('+'); }
  return Inner.all;
}
var gen = suspended();
out('generator', gen.next().value, gen.next('A').value, gen.next('C').value);

function withDirectEval() {
  var hidden = 'h';
  class C { static read() { return eval('hidden'); } }
  for (var k in { z: 1 }) { if (!k) continue; }
  var viaWith;
  with ({ hidden: 'with' }) { viaWith = hidden; }
  return C.read() + ',' + viaWith + ',' + eval('typeof undeclaredHere');
}
out('eval', withDirectEval());

function globals() {
  for (var k in { a: 1 }) { if (k) continue; }
  class Reads { static g() { return typeof globalCounter + ':' + globalCounter; } }
  var before = typeof globalCounter;
  globalThis.globalCounter = 5;
  var first = before + ',' + Reads.g();
  Object.defineProperty(globalThis, 'globalCounter', { get: function () { return 7; }, configurable: true });
  return first + ',' + Reads.g();
}
out('globals', globals());

console.log(log.join('\n'));
