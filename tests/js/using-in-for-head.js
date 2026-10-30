// using and await using declarations in the head of a for statement own a
// resource stack for the whole loop: disposed once when the loop ends, on an
// abrupt exit, or when a later head initializer throws.
function check(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + String(actual));
}
var log = [];
function resource(name) {
  return { [Symbol.dispose]() { log.push('dispose ' + name); } };
}

var i = 0;
for (using a = resource('a'); i < 2; i++) { log.push('body ' + i); }
log.push('after');
check(log.join(','), 'body 0,body 1,dispose a,after', 'normal end');

log = [];
try {
  for (using b = resource('b'), c = (() => { throw new Error('boom'); })(); ;) {}
} catch (e) { log.push('caught'); }
check(log.join(','), 'dispose b,caught', 'throwing head');

log = [];
function early() { for (using d = resource('d'); ; ) { return 7; } }
check(early(), 7, 'return value');
check(log.join(','), 'dispose d', 'return');

log = [];
outer: for (using e = resource('e'); ; ) { for (;;) { break outer; } }
check(log.join(','), 'dispose e', 'labelled break');

var threw = false;
try { for (using g = null; g === null; g = resource('g')) {} } catch (e) { threw = e instanceof TypeError; }
check(threw, true, 'binding is immutable');

log = [];
{
  using x = resource('outer-x');
  var j = 0;
  for (using x = resource('inner-x'); j < 2; j++) { using y = resource('y' + j); }
  log.push('end of block');
}
check(log.join(','), 'dispose y0,dispose y1,dispose inner-x,end of block,dispose outer-x', 'nested');

var captured = [];
for (using h = resource('h'), k = resource('k'); captured.length < 2;) { captured.push(() => h); }
check(captured[0]() === captured[1](), true, 'closures share the binding');

var asyncLog = [];
async function awaited() {
  var n = 0;
  for (await using r = { async [Symbol.asyncDispose]() { asyncLog.push('async dispose'); } }; n < 2; n++) {
    asyncLog.push('iteration ' + n);
  }
  asyncLog.push('after loop');
}
awaited();
__fsDrain();
check(asyncLog.join(','), 'iteration 0,iteration 1,async dispose,after loop', 'await using');
print('using in for head ok');
