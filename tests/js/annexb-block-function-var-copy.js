// Annex B.3.3 applicability and Annex B.3.2.4 duplicate block functions.
function check(value, label) { if (!value) throw new Error(label); }

// A block function is not Annex B applicable when an enclosing block already
// declares the name lexically; the outer declaration stays visible.
(function() {
  {
    function f() { return 1; }
    { function f() { return 2; } }
  }
  check(f() === 1, 'inner block function does not overwrite the var binding');
})();

// A sloppy block or switch body may declare a function name twice; the last wins.
(function() {
  {
    function d() { return 1; }
    function d() { return 2; }
    check(d() === 2, 'last duplicate wins in a block');
  }
  check(d() === 2, 'var copy sees the last duplicate');
  switch (0) {
    case 0:
      function s() { return 1; }
    default:
      function s() { return 2; }
  }
  check(s() === 2, 'last duplicate wins in a switch');
})();

// "arguments" is a parameter name once the arguments object exists.
(function(x) {
  check(Object.prototype.toString.call(arguments) === '[object Arguments]', 'arguments object before');
  {
    function arguments() {}
    check(typeof arguments === 'function', 'block binding');
  }
  check(Object.prototype.toString.call(arguments) === '[object Arguments]', 'arguments object after');
})(1);
