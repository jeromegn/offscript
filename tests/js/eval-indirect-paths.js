// Indirect eval semantics on both eval paths: sloppy code without top-level
// lexical declarations takes the direct oxc-to-data path (docs/eval-direct-path.md);
// strict code, top-level let/const/class, directives, direct eval or `with`
// inside, and syntax errors take the general unit path. Every outcome below was
// produced by node (v26); QuickJS agrees. Whole-module runs have no dynamic
// compiler, so the cases only run where eval is a function (the linked-unit
// harnesses: tier0_js_corpus, tier0_independent_js_corpus, and the CLI).
// Each case: [label, source]. Evaluated with indirect eval, in order, in one realm.
var CASES = [
  // completion values
  ['expr', '1 + 2'],
  ['empty', ''],
  ['var only', 'var c1 = 5;'],
  ['expr then var', '7; var c2;'],
  ['while none', '1; while (false) {}'],
  ['while some', 'var w = 0; while (w < 3) { w++; }'],
  ['do while', 'var dw = 0; do { dw += 2; } while (dw < 5)'],
  ['for', 'for (var f = 0; f < 4; f++) f * 10;'],
  ['for break', 'for (var fb = 0; fb < 9; fb++) { if (fb == 3) break; fb; }'],
  ['for continue', 'for (var fc = 0; fc < 3; fc++) { fc; continue; }'],
  ['for in', 'for (var k in {a: 1, b: 2}) k;'],
  ['labelled break', 'l: { 5; break l; 6; }'],
  ['labelled empty', '9; l2: { break l2; }'],
  ['if true', 'if (true) "t"; else "f"'],
  ['if false no else', '3; if (false) 4;'],
  ['switch', 'switch (2) { case 1: "one"; case 2: "two"; case 3: "three"; break; default: "d" }'],
  ['switch none', '8; switch (5) { case 1: 1 }'],
  ['try', 'try { 1 } catch (e) { 2 }'],
  ['catch', 'try { throw 3 } catch (e) { e * 2 }'],
  ['finally', '2; try { 3 } finally { 4 }'],
  ['finally empty', 'try { 5 } finally { }'],
  ['block', '{ 1; { 2; } }'],
  ['function decl completion', '6; function cf() {}'],
  ['function expr', '(function () { return 11; })()'],
  ['object literal', '({a: 1}).a'],
  ['comma', '1, 2, 3'],
  ['template', '`x${1 + 1}y`'],
  ['regexp', '/a+/.test("caab")'],
  ['class expr', '(class { static m() { return 12; } }).m()'],
  ['arrow this', '(() => this === globalThis)()'],
  ['this', 'this === globalThis'],
  ['typeof undeclared', 'typeof notDeclaredAnywhere'],
  ['delete undeclared', 'delete notDeclaredAnywhere2'],
  ['undeclared assignment', 'implicitGlobal1 = 4; implicitGlobal1'],
  // declarations: global, configurable, deletable
  ['var global', 'var dv1 = 1; dv1'],
  ['function global', 'function df1() { return 2; } df1()'],
  ['annex b block function', '{ function blockF() { return 13; } } typeof blockF'],
  ['var redeclared', 'var dv1; dv1'],
  ['function shadows var', 'function dv1() { return 14; } typeof dv1'],
  ['generator decl', 'function* gen1() { yield 1; yield 2; } [...gen1()].join()'],
  ['async decl', 'async function af1() { return 1; } typeof af1'],
  ['var in function stays local', 'function local1() { var inner1 = 1; return typeof inner1; } local1() + typeof inner1'],
  ['closure over global', 'var cg = 1; function readCg() { return cg; } cg = 2; readCg()'],
  // eval in eval, aliases
  ['nested indirect', 'var ne = 3; (0, eval)("ne + 1")'],
  ['nested direct at top', 'var nd = 4; eval("nd + 1")'],
  ['direct eval declares global', 'eval("var fromDirect = 15"); fromDirect'],
  ['alias', 'var aliasEval = eval; aliasEval("typeof aliasEval")'],
  ['shadowed eval', 'function sh() { var eval = function (s) { return "s:" + s; }; return eval("1"); } sh()'],
  ['function using direct eval', 'function de(p) { var q = 2; return eval("p * q"); } de(8)'],
  ['with statement', 'with ({wx: 3}) { wx * 2 }'],
  // errors
  ['syntax error', 'var = 1'],
  ['early error', 'let let = 1'],
  ['duplicate lexical', 'let dupL = 1; let dupL = 2;'],
  ['return outside function', 'return 1'],
  ['new.target top', 'new.target'],
  ['throws', 'throw new RangeError("r")'],
  ['reference error', 'missingName + 1'],
  // strict and lexical code (general path)
  ['strict var private', '"use strict"; var strictV = 1; typeof strictV'],
  ['strict function private', '"use strict"; function strictF() {} typeof strictF'],
  ['let private', 'let lv = 2; lv * 3'],
  ['const private', 'const cv = 3; cv'],
  ['class private', 'class EC { m() { return 4; } } new EC().m()'],
  ['directive string', '"just a string"'],
  ['commented string', '/* c */ "str"'],
  // functions outliving the eval, hot
  ['factory', 'function makeAdder(n) { return function (x) { return x + n; }; } makeAdder(5)(5)'],
];
var EXTRA = function (label) {
  // Observations after each case, independent of the result.
  return label;
};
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
var EXPECTED = [
"expr => number:3",
"empty => undefined:undefined",
"var only => undefined:undefined",
"expr then var => number:7",
"while none => undefined:undefined",
"while some => number:2",
"do while => number:6",
"for => number:30",
"for break => undefined:undefined",
"for continue => number:2",
"for in => string:b",
"labelled break => number:5",
"labelled empty => number:9",
"if true => string:t",
"if false no else => undefined:undefined",
"switch => string:three",
"switch none => undefined:undefined",
"try => number:1",
"catch => number:6",
"finally => number:3",
"finally empty => number:5",
"block => number:2",
"function decl completion => number:6",
"function expr => number:11",
"object literal => number:1",
"comma => number:3",
"template => string:x2y",
"regexp => boolean:true",
"class expr => number:12",
"arrow this => boolean:true",
"this => boolean:true",
"typeof undeclared => string:undefined",
"delete undeclared => boolean:true",
"undeclared assignment => number:4",
"var global => number:1",
"function global => number:2",
"annex b block function => string:function",
"var redeclared => number:1",
"function shadows var => string:function",
"generator decl => string:1,2",
"async decl => string:function",
"var in function stays local => string:numberundefined",
"closure over global => number:2",
"nested indirect => number:4",
"nested direct at top => number:5",
"direct eval declares global => number:15",
"alias => string:function",
"shadowed eval => string:s:1",
"function using direct eval => number:16",
"with statement => number:6",
"syntax error => throw:SyntaxError",
"early error => throw:SyntaxError",
"duplicate lexical => throw:SyntaxError",
"return outside function => throw:SyntaxError",
"new.target top => throw:SyntaxError",
"throws => throw:RangeError",
"reference error => throw:ReferenceError",
"strict var private => string:number",
"strict function private => string:function",
"let private => number:6",
"const private => number:3",
"class private => number:4",
"directive string => string:just a string",
"commented string => string:str",
"factory => number:10",
"global c1 => c=true e=true w=true number:5",
"global c2 => c=true e=true w=true undefined:undefined",
"global w => c=true e=true w=true number:3",
"global f => c=true e=true w=true number:4",
"global dv1 => c=true e=true w=true function",
"global df1 => c=true e=true w=true function",
"global blockF => c=true e=true w=true function",
"global gen1 => c=true e=true w=true function",
"global af1 => c=true e=true w=true function",
"global cg => c=true e=true w=true number:2",
"global ne => c=true e=true w=true number:3",
"global nd => c=true e=true w=true number:4",
"global fromDirect => c=true e=true w=true number:15",
"global implicitGlobal1 => c=true e=true w=true number:4",
"global inner1 => absent",
"global strictV => absent",
"global strictF => absent",
"global lv => absent",
"global cv => absent",
"global EC => absent",
"global makeAdder => c=true e=true w=true function",
"global k => c=true e=true w=true string:b",
"delete c1:true:false c2:true:false w:true:false f:true:false dv1:true:false df1:true:false blockF:true:false gen1:true:false af1:true:false cg:true:false ne:true:false nd:true:false fromDirect:true:false implicitGlobal1:true:false makeAdder:true:false k:true:false"
];
var indirectPathLog = [];
let scriptLexical = 'lexical';
if (typeof globalThis.eval === 'function') {
  var got = runCases(globalThis.eval, CASES);
  for (var line = 0; line < Math.max(got.length, EXPECTED.length); line++) {
    if (got[line] !== EXPECTED[line]) indirectPathLog.push('mismatch: ' + got[line] + ' | expected ' + EXPECTED[line]);
  }
  // Repeating a source reuses its compiled unit: declarations are made again.
  for (var again = 0; again < 3; again++) {
    if ((0, eval)('var repeated = (typeof repeated === "number" ? repeated : 0) + 1; function repeatedF() { return repeated; } repeatedF()') !== again + 1) indirectPathLog.push('repeat ' + again);
    if (delete globalThis.repeatedF !== true) indirectPathLog.push('repeat delete ' + again);
  }
  // Functions created by eval outlive it, are called later and get hot.
  var adders = [];
  for (var n = 0; n < 30; n++) adders.push((0, eval)('var adderBase' + n + ' = ' + n + '; (function (x) { var s = 0; for (var i = 0; i < x; i++) s += i + adderBase' + n + '; return s; })'));
  var hot = 0;
  for (var round = 0; round < 300; round++) for (var a = 0; a < adders.length; a++) hot += adders[a](5);
  if (hot !== 300 * (30 * 10 + 5 * 435)) indirectPathLog.push('hot adders ' + hot);
  // A deleted eval binding is gone for code that read it before.
  (0, eval)('var cachedGlobal = 1; function readCachedGlobal() { return typeof cachedGlobal === "undefined" ? "gone" : cachedGlobal; }');
  for (var r = 0; r < 5; r++) readCachedGlobal();
  delete globalThis.cachedGlobal;
  if (readCachedGlobal() !== 'gone') indirectPathLog.push('deleted binding still read');
  (0, eval)('var cachedGlobal = 2');
  if (readCachedGlobal() !== 2) indirectPathLog.push('redeclared binding not read');
  // A global let declared by a script blocks an eval var of the same name.
  try { (0, eval)('var scriptLexical = 1'); indirectPathLog.push('no conflict error'); }
  catch (e) { if (!(e instanceof SyntaxError)) indirectPathLog.push('conflict error type ' + e); }
  if (scriptLexical !== 'lexical') indirectPathLog.push('lexical overwritten');
  // Non-configurable, non-writable global properties block function declarations.
  Object.defineProperty(globalThis, 'frozenGlobal', { value: 1, writable: false, enumerable: false, configurable: false });
  try { (0, eval)('function frozenGlobal() {}'); indirectPathLog.push('no TypeError'); }
  catch (e) { if (!(e instanceof TypeError)) indirectPathLog.push('frozen error type ' + e); }
  if (typeof frozenGlobal !== 'number') indirectPathLog.push('frozen replaced');
  // eval inside functions created by eval, and from strict callers.
  var strictCaller = (0, eval)('(function () { "use strict"; return (0, eval)("var fromStrictCaller = 1; this === globalThis"); })');
  if (strictCaller() !== true || globalThis.fromStrictCaller !== 1) indirectPathLog.push('strict caller');
}
print(indirectPathLog.length ? indirectPathLog.join('\n') : 'eval indirect paths ok');
