// Released eval units give their arena data back (docs/eval-direct-path.md,
// "Reclaiming eval data"). Nothing an eval made may be freed while it is
// still reachable: functions that outlive the eval and are called much later,
// strings and RegExps from its literals, template objects, closures that tier
// up, Function constructors, a function stored on the global object and then
// deleted. Each `churn` makes hundreds of distinct evals whose results are
// dropped, enough for the release pass (and its collection) to run several
// times and for later evals to reuse the freed memory.
// Whole-module runs have no dynamic compiler; the cases run where eval is a
// function (tier0_js_corpus, tier0_independent_js_corpus, the CLI). The
// expected values below are node's.
var lifetimeLog = [];
function lifetimeCheck(actual, expected, label) {
  if (actual !== expected) lifetimeLog.push(label + ': ' + String(actual) + ' !== ' + String(expected));
}
if (typeof globalThis.eval === 'function') {
  var indirect = globalThis.eval;
  var churned = 0;
  // Direct evals that read their caller take the general unit path.
  var churnDirect = indirect('(function (z, i) { return eval("z + " + i); })');
  var churn = function (round) {
    for (var i = 0; i < 700; i++) {
      churned += indirect('(' + i + ' * 3 + ' + round + ')');
      churned += indirect('function churnFn(a) { return a + ' + i + '; } churnFn(' + round + ')');
      churned += indirect('({ text: "churn' + round + '_' + i + '", n: ' + i + ' }).n');
      churned += churnDirect(round, i);
    }
  };
  // Functions that outlive their evals.
  var made = [];
  for (var m = 0; m < 50; m++) made.push(indirect('(function (x) { var s = "m' + m + '"; return s + ":" + (x + ' + m + '); })'));
  var newFunctions = [];
  for (var f = 0; f < 50; f++) newFunctions.push(new Function('x', 'return "f' + f + '/" + (x * ' + f + ');'));
  // Strings, RegExps and template objects from eval'd literals.
  var strings = [];
  for (var t = 0; t < 50; t++) strings.push(indirect('"literal-' + t + '-' + 'é' + '"'));
  for (var u = 0; u < 50; u++) strings.push(indirect('var holder = ["kept' + u + '", "' + 'x'.repeat(u) + '"]; holder'));
  var regexps = [];
  for (var r = 0; r < 30; r++) regexps.push(indirect('/a(b+)c' + r + '/g'));
  var templates = [];
  for (var q = 0; q < 30; q++) templates.push(indirect('(function (s) { return s; })`one${' + q + '}two' + q + '`'));
  // Functions and literals from direct evals that read their caller.
  var directMade = [];
  for (var d = 0; d < 30; d++) directMade.push(indirect('(function (k) { return eval("(function () { return [\\"d' + d + '\\", k]; })"); })')(d));
  // A closure called often enough to tier up, then kept.
  var hot = indirect('(function (n) { var acc = 0; for (var i = 0; i < n; i++) acc += i % 7; return acc; })');
  var hotSum = 0;
  for (var h = 0; h < 3000; h++) hotSum += hot(20);
  // A function stored on the global object, then deleted.
  indirect('function globalEvalFn() { return "global-eval-fn"; }');
  var globalRef = globalEvalFn;
  lifetimeCheck(delete globalThis.globalEvalFn, true, 'delete global eval function');
  lifetimeCheck(typeof globalEvalFn, 'undefined', 'deleted global eval function');
  churn(1);
  churn(2);
  // Everything made before the churn is intact and usable.
  for (var m2 = 0; m2 < made.length; m2++) lifetimeCheck(made[m2](1), 'm' + m2 + ':' + (1 + m2), 'eval function ' + m2);
  for (var f2 = 0; f2 < newFunctions.length; f2++) lifetimeCheck(newFunctions[f2](2), 'f' + f2 + '/' + (2 * f2), 'Function ' + f2);
  for (var t2 = 0; t2 < 50; t2++) {
    lifetimeCheck(strings[t2], 'literal-' + t2 + '-é', 'literal string ' + t2);
    var keyed = {};
    keyed[strings[t2]] = t2;
    lifetimeCheck(keyed['literal-' + t2 + '-é'], t2, 'literal string as key ' + t2);
  }
  for (var u2 = 0; u2 < 50; u2++) {
    var held = strings[50 + u2];
    lifetimeCheck(held[0], 'kept' + u2, 'array literal string ' + u2);
    lifetimeCheck(held[1].length, u2, 'array literal length ' + u2);
  }
  for (var r2 = 0; r2 < regexps.length; r2++) {
    var re = regexps[r2];
    re.lastIndex = 0;
    var match = re.exec('xxabbbc' + r2 + 'yy');
    lifetimeCheck(match && match[1], 'bbb', 'eval RegExp exec ' + r2);
    lifetimeCheck(re.source, 'a(b+)c' + r2, 'eval RegExp source ' + r2);
  }
  for (var q2 = 0; q2 < templates.length; q2++) {
    lifetimeCheck(templates[q2].join('|'), 'one|two' + q2, 'template strings ' + q2);
    lifetimeCheck(templates[q2].raw[1], 'two' + q2, 'template raw ' + q2);
  }
  for (var d2 = 0; d2 < directMade.length; d2++) lifetimeCheck(directMade[d2]().join('/'), 'd' + d2 + '/' + d2, 'direct eval function ' + d2);
  var hotAgain = 0;
  for (var h2 = 0; h2 < 1000; h2++) hotAgain += hot(20);
  lifetimeCheck(hotSum, 3000 * 57, 'hot closure before');
  lifetimeCheck(hotAgain, 1000 * 57, 'hot closure after churn');
  lifetimeCheck(globalRef(), 'global-eval-fn', 'deleted global function still callable');
  lifetimeCheck(made[7].toString(), '(function (x) { var s = "m7"; return s + ":" + (x + 7); })'.slice(1, -1), 'eval function source');
  // Drop everything, churn again, and make new ones in the reused memory.
  made = newFunctions = strings = regexps = templates = hot = globalRef = directMade = null;
  churn(3);
  var fresh = [];
  for (var n = 0; n < 40; n++) fresh.push(indirect('({ name: "fresh' + n + '", f: function () { return ' + n + ' * 2; } })'));
  churn(4);
  for (var n2 = 0; n2 < fresh.length; n2++) {
    lifetimeCheck(fresh[n2].name, 'fresh' + n2, 'fresh literal ' + n2);
    lifetimeCheck(fresh[n2].f(), n2 * 2, 'fresh function ' + n2);
  }
  lifetimeCheck(churned, 5892600, 'churn results');
}
print(lifetimeLog.length ? lifetimeLog.join('\n') : 'eval reclaim lifetimes ok');
