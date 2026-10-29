// Annex B.3.3: function declarations as the body of an if statement are
// treated as if they were wrapped in a block. Annex B.3.5: a sloppy for-in
// head may carry a var initializer.
function check(value, label) { if (!value) throw new Error(label); }

(function() {
  var before = typeof f;
  if (true) function f() { return 1; }
  check(before === 'undefined', 'binding is hoisted as undefined');
  check(f() === 1, 'then declaration is initialized when evaluated');
})();

(function() {
  if (false) function f() { return 1; } else function g() { return 2; }
  check(typeof f === 'undefined', 'skipped then declaration stays undefined');
  check(g() === 2, 'else declaration is initialized');
})();

(function() {
  var seen;
  if (true) ; else function f() {}
  seen = typeof f;
  check(seen === 'undefined', 'unused else declaration is undefined');
  if (false) ; else function h() { return 3; }
  check(h() === 3, 'else-only declaration');
})();

(function() {
  var f = 'outer';
  { let f = 'lexical'; if (true) function f() {} }
  check(f === 'outer', 'a conflicting lexical binding suppresses the var copy');
})();

if (true) function globalIf() { return 'g'; }
check(globalIf() === 'g', 'global code if declaration');

(function() {
  var effects = 0;
  for (var a = ++effects in {});
  check(effects === 1 && a === 1, 'initializer runs once and assigns');

  var stored;
  for (var b = 0 in stored = b, {});
  check(stored === 0, 'initializer is visible to the object expression');

  var iterations = 0;
  effects = 0;
  for (var c = (++effects, -1) in stored = c, { x: 0, y: 1, z: 2 }) { ++iterations; }
  check(stored === -1 && effects === 1 && iterations === 3, 'initializer evaluated once for many keys');
})();
