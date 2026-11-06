// Resource handlers preserve completion values and chain disposal exceptions.
function same(actual, expected) {
  if (actual !== expected) throw new Error(String(actual) + ' !== ' + String(expected));
}
var log = [];
function resource(name, error) {
  return { [Symbol.dispose]() {
    log.push(name);
    if (error) throw error;
  } };
}
function returned() {
  using a = resource('return');
  return { value: 19 };
}
same(returned().value, 19);
same(log.join(','), 'return');

log = [];
var bodyError = new Error('body');
var firstError = new Error('first');
var lastError = new Error('last');
try {
  using a = resource('first', firstError), b = resource('last', lastError);
  throw bodyError;
} catch (e) {
  same(e instanceof SuppressedError, true);
  same(e.error, firstError);
  same(e.suppressed.error, lastError);
  same(e.suppressed.suppressed, bodyError);
}
same(log.join(','), 'last,first');

log = [];
for (var iteration = 0; iteration < 3; iteration++) {
  using a = resource('iteration ' + iteration);
  if (iteration === 0) continue;
  break;
}
same(log.join(','), 'iteration 0,iteration 1');

log = [];
for (using a = resource('head'); ; ) {
  using b = resource('body');
  break;
}
same(log.join(','), 'body,head');

log = [];
switch (1) {
  case 1: {
    using a = resource('switch');
    log.push('case');
    break;
  }
}
same(log.join(','), 'case,switch');

log = [];
function* suspended() {
  using a = resource('generator');
  yield 1;
  return 2;
}
var g = suspended();
same(g.next().value, 1);
same(log.length, 0);
same(g.return(7).value, 7);
same(log.join(','), 'generator');

// Binding cells survive through disposal and remain observable through an
// escaping closure, even though the resource records are released immediately.
var saved;
{
  using a = { value: 29, [Symbol.dispose]() { same(saved(), a); } };
  saved = () => a;
}
same(saved().value, 29);
print('tier0 using cleanup ok');
