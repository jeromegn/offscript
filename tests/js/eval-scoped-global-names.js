// A direct eval inside a function keeps that function's subtree on scope
// walks, while the rest of the script still reads its globals directly.
// The direct evals sit in a Function-constructor body (a script for the
// dynamic compiler), so whole-module compilation never sees them.
var heap = 1;
function check(value, expected) {
  if (value !== expected) throw new Error(String(value) + ' != ' + String(expected));
}
var body = `
  var log = [];
  function useHeap() { return heap; }
  function writeHeap(value) { heap = value; return heap; }
  check(useHeap(), 1);
  check((function () { eval('var heap = 2'); return heap; })(), 2);
  check((function () { eval('var heap = 3'); function inner() { return heap; } return inner(); })(), 3);
  check((function () { eval('var heap = 4'); return (() => heap)(); })(), 4);
  check((function () { var f = function () { return heap; }; eval('var heap = 5'); return f(); })(), 5);
  check((function* () { eval('var heap = 6'); yield heap; })().next().value, 6);
  check((function () { eval('var heap = 0'); heap = 7; return heap; })(), 7);
  check(heap, 1);
  check((function (a = eval('var heap = 8'), b = () => heap) { return b(); })(), 8);
  check((function () { eval('var later = 9'); return typeof later; })(), 'number');
  check(typeof later, 'undefined');
  check((function () {
    eval('var heap = 10');
    class C { m() { return heap; } static s = heap; }
    return new C().m() + C.s;
  })(), 20);
  check((function () { try { throw 0; } catch (e) { eval('var heap = 11'); } return heap; })(), 11);
  check((function () {
    function mid() { eval('var heap = 12'); return function () { return function () { return heap; }; }; }
    return mid()()();
  })(), 12);
  check((function () { var g = (0, eval); g('var indirectGlobal = 13'); return indirectGlobal; })(), 13);
  check((function () { eval('function heap() { return 14; }'); return heap(); })(), 14);
  check((function () { 'use strict'; eval('var heap = 15'); return heap; })(), 1);
  check((() => { eval('var heap = 17'); return heap; })(), 17);
  (function () { eval(''); log.push(heap); })();
  check(writeHeap(16), 16);
  check(useHeap(), 16);
  check(log.join(), '1');
  return 'ok';
`;
var result = 'ok';
if (typeof globalThis.eval === 'function') {
  var make = null;
  try { make = new Function('check', body); } catch (e) { make = null; }
  if (make !== null) result = make(check);
}
print(result);
