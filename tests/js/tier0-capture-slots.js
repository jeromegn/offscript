// Promoted bodies read and write captures in the Scope storage their
// interpreted ancestors created (docs/tier0-capture-slots.md). Every case
// runs often enough for the inner function to be promoted while its parent
// stays interpreted, then for the parent to be promoted as well, so both
// storage layouts serve the same closures. The unused generators keep each
// parent's bytecode emitted at preparation (no creation plan), whose
// recorded layout the promoted children use.
var log = [];
function check(label, value) { log.push(label + '=' + value); }

// Module pattern: siblings and module state captured from an IIFE that runs once.
var mod = (function () {
  function* full() {}
  var count = 0, prefix = 'n';
  function name(i) { count++; return prefix + i; }
  function walk(list) {
    function* full() {}
    var out = [];
    (function visit(items) {
      for (var i = 0; i < items.length; i++) {
        if (typeof items[i] === 'object') visit(items[i]); else out.push(name(items[i]));
      }
    })(list);
    return out.join(',');
  }
  return { walk: walk, count: function () { return count; }, rename: function (p) { prefix = p; } };
})();
var walked;
for (var i = 0; i < 3000; i++) walked = mod.walk([1, [2, [3]], 4]);
check('walk', walked);
mod.rename('m');
check('renamed', mod.walk([5, [6]]));
check('count', mod.count());

// A named expression's own name, read by a nested child and shadowed by a parameter elsewhere.
var fact = function f(n) { function* full() {} var g = function () { return f; }; return n <= 1 ? 1 : n * g()(n - 1); };
var factorial = 0;
for (var i = 0; i < 3000; i++) factorial = fact(5);
check('named', factorial);
function shadow(n) { function* full() {} return (function (m) { function* full() {} return function () { return n + m; }; })(n * 2); }
var shadowed = 0;
for (var i = 0; i < 3000; i++) shadowed = shadow(i)();
check('shadow', shadowed);

// Block lexical environments, per-iteration bindings and TDZ.
function blocks(k) {
  function* full() {}
  var result = [];
  {
    let a = k;
    const b = k * 10;
    var read = function () { return a + b; };
    result.push(read());
    a = a + 1;
    result.push(read());
  }
  var fs = [];
  for (let j = 0; j < 3; j++) fs.push(function () { return j * k; });
  for (var x = 0; x < fs.length; x++) result.push(fs[x]());
  var late = function () { return later; };
  try { late(); result.push('no tdz'); } catch (e) { result.push(e instanceof ReferenceError); }
  let later = 'set';
  result.push(late());
  return result.join(' ');
}
var blocked;
for (var i = 0; i < 2000; i++) blocked = blocks(i % 7);
check('blocks', blocked);

// Writes, const assignment and arguments captured by an arrow.
function counter(start) {
  function* full() {}
  var value = start;
  const fixed = 1;
  var bump = function (by) { value += by; return value; };
  var bad = function () { 'use strict'; try { fixed = 2; return 'assigned'; } catch (e) { return e instanceof TypeError; } };
  var first = () => arguments[0] + arguments.length;
  return [bump(1), bump(2), bad(), first(), value].join(' ');
}
var counted;
for (var i = 0; i < 3000; i++) counted = counter(i % 5, 'x');
check('counter', counted);

// Three levels, the middle one interpreted or promoted.
function outer(a) {
  function* full() {}
  var b = a + 1;
  function middle(c) {
    function* full() {}
    var d = c + b;
    function inner(e) { return a + b + d + e; }
    return inner(1) + inner(2);
  }
  return middle(3);
}
var nested = 0;
for (var i = 0; i < 4000; i++) nested += outer(i % 3);
check('nested', nested);

// Closures created before and after their parent is promoted keep their storage.
function make(v) { function* full() {} var held = v; return function () { return held; }; }
var early = [];
for (var i = 0; i < 5; i++) early.push(make('e' + i));
var made;
for (var i = 0; i < 3000; i++) made = make(i)();
var calls = '';
for (var r = 0; r < 600; r++) { calls = ''; for (var i = 0; i < early.length; i++) calls += early[i](); }
check('early', calls + ' ' + made);

print(log.join('\n'));
