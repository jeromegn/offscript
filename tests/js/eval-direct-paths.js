// Direct eval semantics on both eval paths. Code that declares nothing and
// reads nothing from its caller (no free identifier, no `this`) and has a
// sloppy caller takes the direct oxc-to-data path (docs/eval-direct-path.md);
// everything else, the caller's variable environment, `this`, `arguments`,
// `new.target`, `super`, private names, initializers, defaults, generators and
// async functions, conflicts and errors, takes the general unit path. Every
// outcome was produced by node (v26); QuickJS agrees. Whole-module runs have
// no dynamic compiler, so the cases run where eval is a function: the
// linked-unit harnesses (tier0_js_corpus, tier0_independent_js_corpus) and
// the CLI. Direct eval syntax stays inside source text for that reason.
// Not here because they fail on main before this change (both paths): eval
// of `super()` in a derived constructor (ReferenceError) and of `this.#x`
// (TypeError, unsupported); see docs/eval-direct-path.md.
// Shared by the generator (node) and the regression: evaluate the cases and describe each outcome.
function describeValue(v) {
  if (typeof v === 'function') return 'function';
  if (typeof v === 'symbol') return 'symbol';
  if (v !== null && typeof v === 'object') return 'object:' + Object.prototype.toString.call(v);
  if (typeof v === 'string') return 'string:' + v;
  return typeof v + ':' + String(v);
}
function runCases(indirect, cases) {
  var out = [];
  for (var i = 0; i < cases.length; i++) {
    var r;
    try { r = describeValue(indirect(cases[i][1])); }
    catch (e) { r = 'throw:' + (e && e.constructor ? e.constructor.name : String(e)); }
    out.push(cases[i][0] + ' => ' + r);
  }
  var names = ['c1', 'c2', 'w', 'f', 'dv1', 'df1', 'blockF', 'gen1', 'af1', 'cg', 'ne', 'nd', 'fromDirect', 'implicitGlobal1',
    'inner1', 'strictV', 'strictF', 'lv', 'cv', 'EC', 'makeAdder', 'k'];
  for (var j = 0; j < names.length; j++) {
    var d = Object.getOwnPropertyDescriptor(globalThis, names[j]);
    out.push('global ' + names[j] + ' => ' + (d ? 'c=' + d.configurable + ' e=' + d.enumerable + ' w=' + d.writable + ' ' + describeValue(d.value) : 'absent'));
  }
  var deleted = [];
  for (var m = 0; m < names.length; m++) {
    if (Object.getOwnPropertyDescriptor(globalThis, names[m])) deleted.push(names[m] + ':' + (delete globalThis[names[m]]) + ':' + (names[m] in globalThis));
  }
  out.push('delete ' + deleted.join(' '));
  return out;
}
// Each case is indirect-eval'd once; its completion value is the observation. Direct evals inside.
var DCASES = [
  ['caller var env', '(function () { eval("var dv = 1"); return typeof dv + ":" + dv; })()'],
  ['caller var deletable', '(function () { eval("var dv2 = 1"); return delete dv2; })()'],
  ['caller param var', '(function (p) { eval("var p = 5"); return p; })(1)'],
  ['caller function decl', '(function () { eval("function inner() { return 7; }"); return inner(); })()'],
  ['caller lexical private', '(function () { eval("let lx = 1"); return typeof lx; })()'],
  ['strict caller private var', '(function () { "use strict"; eval("var sv = 1"); return typeof sv; })()'],
  ['strict code private var', '(function () { eval("\\"use strict\\"; var sv2 = 1"); return typeof sv2; })()'],
  ['this', '(function () { return eval("this") === globalThis; })()'],
  ['method this', '({ m: function () { return eval("this.tag"); }, tag: "t" }).m()'],
  ['arguments', '(function (a, b) { return eval("arguments.length + a + b"); })(1, 2)'],
  ['mapped arguments write', '(function (a) { eval("arguments[0] = 9"); return a; })(1)'],
  ['new.target', '(function () { function F() { return eval("new.target === F"); } return new F() instanceof F; })()'],
  ['new.target value', '(function () { var seen; function F() { seen = eval("new.target"); } new F(); return seen === F; })()'],
  ['super property', '(function () { var base = { g() { return "base"; } }; var o = { __proto__: base, g() { return eval("super.g()") + "!"; } }; return o.g(); })()'],
  ['field initializer', '(function () { class C { f = eval("this.constructor.name"); } return new C().f; })()'],
  ['field initializer arguments', '(function () { try { class C { f = eval("arguments"); } new C(); return "no error"; } catch (e) { return e.name; } })()'],
  ['parameter default', '(function (a, b = eval("a * 2")) { return b; })(4)'],
  ['parameter default var', '(function (a = eval("var pv = 3; pv")) { var pv; return a + ":" + typeof pv; })()'],
  ['arrow', '(function () { var q = 5; return (() => eval("q + 1"))(); })()'],
  ['arrow this', '({ v: 8, m() { return (() => eval("this.v"))(); } }).m()'],
  ['generator suspended', '(function () { function* g() { var x = 1; yield eval("x + 1"); eval("var y = 10"); yield y + x; } var it = g(); return it.next().value + "," + it.next().value; })()'],
  ['async across await', '(function () { globalThis.asyncAcrossAwait = "pending"; async function a() { var x = 2; await null; eval("var z = x * 3"); globalThis.asyncAcrossAwait = z; } a(); return globalThis.asyncAcrossAwait; })()'],
  ['lexical conflict', '(function () { let c = 1; try { eval("var c = 2"); return "no error"; } catch (e) { return e.name; } })()'],
  ['block lexical conflict', '(function () { { let c2 = 1; try { eval("var c2 = 2"); return "no error"; } catch (e) { return e.name; } } })()'],
  ['function name conflict', '(function () { let fc = 1; try { eval("function fc() {}"); return "no error"; } catch (e) { return e.name; } })()'],
  ['catch param no conflict', '(function () { try { throw 1; } catch (e) { eval("var e = 2"); return e; } })()'],
  ['syntax error', '(function () { try { eval("var = "); return "ok"; } catch (e) { return e.name; } })()'],
  ['completion loop', '(function () { return eval("for (var i = 0; i < 3; i++) i * 2;"); })()'],
  ['completion try finally', '(function () { return eval("1; try { 2 } finally { 3 }"); })()'],
  ['completion labelled break', '(function () { return eval("x: { 4; break x; }"); })()'],
  ['completion empty', '(function () { return eval("var nothing;"); })()'],
  ['eval in eval', '(function () { var n = 1; return eval("var m = 2; eval(\\"n + m\\")"); })()'],
  ['aliased eval is indirect', '(function () { var local = 1; var e = eval; return e("typeof local"); })()'],
  ['shadowed eval', '(function () { var eval = function (s) { return "shadow:" + s; }; return eval("1"); })()'],
  ['outlives call', '(function () { var made = (function () { var k = 3; return eval("(function (x) { return x + k; })"); })(); var s = 0; for (var i = 0; i < 2000; i++) s += made(i); return s; })()'],
  ['closure sees eval var', '(function () { var dynamicOuter2 = 10; function g() { var before = function () { return dynamicOuter2; }; eval("var dynamicOuter2 = 12"); return before(); } return g(); })()'],
  ['cached site after eval adds var', '(function () { var hits = []; function h(add) { for (var i = 0; i < 3; i++) { if (add && i === 1) eval("var shadowed = \\"local\\""); hits.push(typeof shadowed === "undefined" ? "u" : shadowed); } } var shadowed = "outer"; h(false); h(true); return hits.join(); })()'],
  ['hot loop with eval var', '(function () { var t = 0; for (var i = 0; i < 300; i++) { eval("var w = " + (i % 5)); t += w; } return t; })()'],
  ['with and eval', '(function () { var o = { wv: 2 }; with (o) { return eval("wv * 3"); } })()'],
  ['independent JSON', '(function () { return JSON.stringify(eval("({\\"a\\": [1, 2, {\\"b\\": null}]})")); })()'],
  ['independent closure', '(function (v) { return eval("(function (q) { return q * 2; })")(v); })(21)'],
  ['independent strict caller octal', '(function () { "use strict"; try { return eval("010"); } catch (e) { return e.name; } })()'],
  ['independent new.target in function', '(function () { function F() { return eval("new.target"); } return F() === undefined; })()'],
  ['global direct eval', 'eval("var globalDirect = 5"); typeof globalDirect + ":" + delete globalDirect'],
];
function runDirectCases(indirect, cases) {
  var out = [];
  for (var i = 0; i < cases.length; i++) {
    var r;
    try { r = describeValue(indirect(cases[i][1])); } catch (e) { r = 'throw:' + (e && e.constructor ? e.constructor.name : String(e)); }
    out.push(cases[i][0] + ' => ' + r);
  }
  return out;
}
var EXPECTED_DIRECT = [
"caller var env => string:number:1",
"caller var deletable => boolean:true",
"caller param var => number:5",
"caller function decl => number:7",
"caller lexical private => string:undefined",
"strict caller private var => string:undefined",
"strict code private var => string:undefined",
"this => boolean:true",
"method this => string:t",
"arguments => number:5",
"mapped arguments write => number:9",
"new.target => boolean:true",
"new.target value => boolean:true",
"super property => string:base!",
"field initializer => string:C",
"field initializer arguments => string:SyntaxError",
"parameter default => number:8",
"parameter default var => string:3:undefined",
"arrow => number:6",
"arrow this => number:8",
"generator suspended => string:2,11",
"async across await => string:pending",
"lexical conflict => string:SyntaxError",
"block lexical conflict => string:SyntaxError",
"function name conflict => string:SyntaxError",
"catch param no conflict => number:2",
"syntax error => string:SyntaxError",
"completion loop => number:4",
"completion try finally => number:2",
"completion labelled break => number:4",
"completion empty => undefined:undefined",
"eval in eval => number:3",
"aliased eval is indirect => string:undefined",
"shadowed eval => string:shadow:1",
"outlives call => number:2005000",
"closure sees eval var => number:12",
"cached site after eval adds var => string:outer,outer,outer,outer,local,local",
"hot loop with eval var => number:600",
"with and eval => number:6",
"independent JSON => string:{\"a\":[1,2,{\"b\":null}]}",
"independent closure => number:42",
"independent strict caller octal => string:SyntaxError",
"independent new.target in function => boolean:true",
"global direct eval => string:number:true"
];
var directPathLog = [];
var directPathsRan = false;
if (typeof globalThis.eval === 'function') {
  directPathsRan = true;
  var gotDirect = runDirectCases(globalThis.eval, DCASES);
  for (var line = 0; line < Math.max(gotDirect.length, EXPECTED_DIRECT.length); line++) {
    if (gotDirect[line] !== EXPECTED_DIRECT[line]) directPathLog.push('mismatch: ' + gotDirect[line] + ' | expected ' + EXPECTED_DIRECT[line]);
  }
}
Promise.resolve().then(function () {}).then(function () {
  if (directPathsRan && globalThis.asyncAcrossAwait !== 6) directPathLog.push('async across await: ' + globalThis.asyncAcrossAwait);
  print(directPathLog.length ? directPathLog.join('\n') : 'eval direct paths ok');
});
