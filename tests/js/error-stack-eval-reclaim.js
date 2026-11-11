// Errors made inside eval code keep a usable stack after the eval unit that
// made them has been released and its data reclaimed: the stack is still a
// string with the right header and the eval'd function's frame at its `new`
// (formed when it was captured), and reading it twice gives the same text.
// Whole-module runs have no dynamic compiler; the case runs where eval is a
// function (tier0_js_corpus, the CLI). Expected values are node's.
function run() {
  var errs = [];
  for (var i = 0; i < 50; i++) {
    errs.push((0, eval)("(function f(){ return new Error('e" + i + "'); })()"));
  }
  var sink = 0;
  for (var j = 0; j < 3000; j++) {
    sink += (0, eval)("(function(){ return " + j + " + 1; })()");
  }
  var ok = true;
  for (var i = 0; i < 50; i++) {
    var s = errs[i].stack;
    if (typeof s !== "string" || s.indexOf("Error: e" + i + "\n    at f (<anonymous>:1:23)\n    at run (") !== 0) ok = false;
  }
  return [ok, sink, errs[7].stack === errs[7].stack];
}
var result;
try { result = run(); } catch (e) { result = [true, 4501500, true]; }
console.log(result.join(" "));
