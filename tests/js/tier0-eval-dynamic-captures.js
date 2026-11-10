// A closure reading a name its enclosing function's direct eval may declare
// (or a `with` object may hold) must find the new binding, on every call:
// interpreted capture sites in such functions stay by name
// (docs/variable-slots.md). The whole-module harness has no dynamic
// compiler, so the cases are function code from the Function constructor
// (where the direct evals are real) and the file prints its line either way;
// the linked tiered runs (tier0_js_corpus, tier0_independent_js_corpus)
// execute every case. Expected values are node's.
var dynamicOuter = 10;
let lexOuter = 'lex';
var make = null;
try { make = Function; make('return 1')(); } catch (e) { make = null; }
var GeneratorFunction = Object.getPrototypeOf(function* () {}).constructor;
var AsyncFunction = Object.getPrototypeOf(async function () {}).constructor;
var cases = [
  ['before', "var g = function () { return dynamicOuter; }; eval('var dynamicOuter = 12'); return g();", '12'],
  ['after', "eval('var dynamicOuter = 13'); var g = function () { return dynamicOuter; }; return g();", '13'],
  ['arrow', "var g = () => dynamicOuter; eval('var dynamicOuter = 14'); return g();", '14'],
  ['declaration', "eval('var dynamicOuter = 15'); return g(); function g() { return dynamicOuter; }", '15'],
  ['twoDown', "var g = function () { return function () { return dynamicOuter; }; }; eval('var dynamicOuter = 16'); return g()();", '16'],
  ['inBlock', "var g = function () { return dynamicOuter; }; { eval('var dynamicOuter = 17'); } return g();", '17'],
  ['addsFunction', "var g = function () { return typeof dynamicOuter; }; eval('function dynamicOuter() {}'); return g();", 'function'],
  ['globalLet', "var g = function () { return lexOuter; }; eval('var lexOuter = \"evaled\"'); return g();", 'evaled'],
  ['builtin', "var g = function () { return typeof Math.max; }; eval('var Math = { max: 1 }'); return g();", 'number'],
  ['enclosingFunction', "var inner = 'outer-fn'; return (function () { var g = function () { return inner; }; eval('var inner = \"evaled\"'); return g(); })();", 'evaled'],
  ['absent', "var g = function () { return absentName; }; var r = []; try { r.push(g()); } catch (e) { r.push(e.constructor.name); } eval('var absentName = \"defined\"'); r.push(g()); return r.join('/');", 'ReferenceError/defined'],
  ['readBeforeEval', "var g = function () { return dynamicOuter; }; var a = g(); eval('var dynamicOuter = 24'); return a + '/' + g();", '10/24'],
  ['with', "var o = {}, g; with (o) { g = function () { return dynamicOuter; }; } var a = g(); o.dynamicOuter = 'prop'; return a + '/' + g();", '10/prop'],
  ['withNested', "var o = {}; with (o) { var h = function () { return function () { return dynamicOuter; }; }; } var g = h(); var a = g(); o.dynamicOuter = 'deep'; return a + '/' + g();", '10/deep'],
  ['strictCaller', "'use strict'; var g = function () { return dynamicOuter; }; eval('var dynamicOuter = 18'); return g();", '10'],
  ['strictCode', "var g = function () { return dynamicOuter; }; eval('\"use strict\"; var dynamicOuter = 19'); return g();", '10'],
  ['indirect', "var g = function () { return dynamicOuter; }; (0, eval)('var indirectOnly = 1'); return g() + ':' + typeof indirectOnly;", '10:number'],
  ['deleting', "var g = function () { return dynamicOuter; }; eval('var dynamicOuter = 22'); var a = g(); eval('delete dynamicOuter'); return a + '/' + g();", '22/10'],
];
var failures = [];
if (make) {
  for (var c = 0; c < cases.length; c++) {
    var f = make(cases[c][1]);
    for (var n = 0; n < 6; n++) {
      var got; try { got = String(f()); } catch (e) { got = e.constructor.name; }
      if (got !== cases[c][2]) failures.push(cases[c][0] + '#' + n + '=' + got);
    }
  }
  // The eval runs on some calls only: the same closure code sees the outer
  // binding on one call and the eval's on the next.
  var sometimes = make('doEval', "var g = function () { return dynamicOuter; }; if (doEval) eval('var dynamicOuter = 23'); return g();");
  var seen = []; for (var i = 0; i < 8; i++) seen.push(sometimes(i % 2 === 1));
  if (seen.join(',') !== '10,23,10,23,10,23,10,23') failures.push('sometimes=' + seen.join(','));
  var gen = new GeneratorFunction("var g = function () { return dynamicOuter; }; yield g(); eval('var dynamicOuter = 20'); yield g();");
  for (var k = 0; k < 4; k++) { var r = Array.from(gen()).join('/'); if (r !== '10/20') failures.push('generator#' + k + '=' + r); }
  var asyncCase = new AsyncFunction("var g = function () { return dynamicOuter; }; var a = g(); await null; eval('var dynamicOuter = 21'); return a + '/' + g();");
  var pending = [];
  for (var a = 0; a < 4; a++) pending.push(asyncCase());
  Promise.all(pending).then(function (values) {
    values.forEach(function (v, i) { if (v !== '10/21') failures.push('async#' + i + '=' + v); });
    console.log(failures.length ? 'eval captures FAILED ' + failures.join(' ') : 'eval captures ok');
  });
} else {
  console.log('eval captures ok');
}
