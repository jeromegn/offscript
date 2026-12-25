// Closures read captures from the slots their enclosing functions recorded.
// src/dynamic/background.rs (node_late_module_captures_use_slots) runs this
// again as a module linked after others were promoted, with the closures and
// then their creators promoted. Valid as a script and as a module.
globalThis.runLateCaptures = (function () {
  function attempt(fn) { try { return fn(); } catch (error) { return error.name; } }

  // Several bindings, written by one closure and read by another.
  function counter(start) {
    var total = start;
    const step = 2;
    let calls = 0;
    function add(n) { calls++; total += n * step; return total; }
    function read() { return total + ':' + calls; }
    return { add: add, read: read };
  }
  function instances() {
    var a = counter(10), b = counter(100);
    return [a.add(1), b.add(1), a.add(2), a.read(), b.read()].join(' ');
  }

  // A call between two reads may change the binding.
  function acrossCall() {
    var held = 'a';
    function set(value) { held = value; }
    function read(between) { var before = held; between(); return before + held; }
    return read(function () { set('b'); });
  }
  // The left value of a compound assignment is read before the right side runs.
  function compoundOrder() {
    var total = 1;
    function bump() { total = 10; return 5; }
    function go() { total += bump(); return total; }
    return go();
  }
  // A captured callee is the function the binding holds now.
  function callee() {
    var op = function () { return 'one'; };
    function call() { return op(); }
    var first = call();
    op = function () { return 'two'; };
    return first + call();
  }

  function uninitialized() {
    function read() { return later; }
    function write() { later = 1; return 'written'; }
    function kind() { return typeof later; }
    var before = [attempt(read), attempt(write), attempt(kind)].join(' ');
    let later = 7;
    return [before, read(), kind(), write(), read()].join(' ');
  }
  function constant() {
    const limit = 3;
    function write() { limit = 4; return 'written'; }
    function read() { return limit; }
    return attempt(write) + read();
  }

  // Environments that a creation plan does not describe.
  function loops() {
    var fns = [];
    for (let i = 0; i < 3; i++) fns.push(function () { i += 10; return i; });
    function call(fn) { return fn(); }
    return fns.map(call).join() + ' ' + fns.map(call).join();
  }
  function blocks(a) {
    var read, caught;
    { let b = a + 1; read = function () { return a + b; }; }
    try { throw 5; } catch (c) { caught = function () { return c + a; }; }
    return read() + ' ' + caught();
  }

  function ownName() {
    var one = 1;
    var factorial = function self(n) { return n < 2 ? one : n * self(n - 1); };
    var write = function self() { 'use strict'; self = 1; return 'written'; };
    return factorial(5) + attempt(write);
  }
  function implicitArguments(a, b) {
    var read = () => arguments[1] + arguments.length;
    return read();
  }
  function shadowed(v) {
    function inner() { var w = v; return (function (v) { return v + w; })(v + '!'); }
    return inner();
  }
  // One spelling, bound in different slots and used as a key and a string.
  function sameSpelling() {
    function one(a) { var same = a; return function () { same += 1; return same; }; }
    function two(x, y) { var pad = x, same = pad + y; return function () { return { same: same }['same'] + y; }; }
    var first = one(1), second = two(10, 5), third = one(100);
    return [first(), second(), third(), first(), second()].join(' ');
  }
  function levels(a) {
    var b = a + 1;
    function middle(c) {
      var d = c + b;
      return function (e) { return [a, b, c, d, e].join(''); };
    }
    return middle(5)(9);
  }
  function generator() {
    var at = 0;
    function* walk() { while (at < 3) yield at++; }
    return Array.from(walk()).join('') + at;
  }
  function accessor() {
    var hits = 0;
    var object = { get value() { hits++; return hits; } };
    return object.value + object.value + hits;
  }

  // A name no enclosing function binds stays global, and live.
  function globals() {
    globalThis.lateGlobal = 'g';
    function read() { return lateGlobal; }
    function local() { var lateGlobal = 'l'; return (function () { return lateGlobal; })(); }
    var first = read() + local();
    globalThis.lateGlobal = 'h';
    return first + read();
  }
  function missing() {
    function kind() { return typeof lateMissing; }
    function read() { return lateMissing; }
    return kind() + ' ' + attempt(read);
  }

  return function () {
    print('instances ' + instances());
    print('acrossCall ' + acrossCall());
    print('compoundOrder ' + compoundOrder());
    print('callee ' + callee());
    print('uninitialized ' + uninitialized());
    print('constant ' + constant());
    print('loops ' + loops());
    print('blocks ' + blocks(1));
    print('ownName ' + ownName());
    print('implicitArguments ' + implicitArguments('x', 'y'));
    print('shadowed ' + shadowed('s'));
    print('sameSpelling ' + sameSpelling());
    print('levels ' + levels(1));
    print('generator ' + generator());
    print('accessor ' + accessor());
    print('globals ' + globals());
    print('missing ' + missing());
  };
})();
runLateCaptures();
