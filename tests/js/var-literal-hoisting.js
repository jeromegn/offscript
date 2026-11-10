// A `var` (or `let`/`const`) initialized with an array or object literal
// after a loop is hoisted and resolved like any other binding
// (docs/variable-slots.md). Before, its declaration ran in place, so a read
// before it found an outer binding of the same name.
var shadowed = 'global';
var log = [];
function out(value) { log.push(String(value)); }

function beforeDeclaration() {
  for (var i = 0; i < 2; i++) {}
  var seen = typeof shadowed + ':' + shadowed;
  var shadowed = [1, 2];
  return seen + ',' + shadowed.length;
}
out(beforeDeclaration());

function outerVar() {
  var name = 'outer';
  function inner() {
    for (var i = 0; i < 1; i++) {}
    var early = name;
    var name = { kind: 'inner' };
    return early + ',' + name.kind;
  }
  return inner();
}
out(outerVar());

function closureBeforeAndAfter() {
  for (var i = 0; i < 1; i++) {}
  var read = function () { return typeof later === 'undefined' ? 'undefined' : later.length; };
  var first = read();
  var later = [1, 2, 3];
  var second = read();
  later = [];
  return first + ',' + second + ',' + read();
}
out(closureBeforeAndAfter());

function manyDeclarators() {
  var n = 0;
  while (n < 3) n++;
  var a = [n], b = { n: n }, c = n * 2, d = [...a, ...a], e = { ...b, m: 1 };
  a.push(4);
  return [a.join('/'), b.n, c, d.join('/'), e.n + e.m].join(';');
}
out(manyDeclarators());

function lexicalAfterLoop() {
  for (var i = 0; i < 1; i++) {}
  var peek = function () { return list.length; };
  var tdz;
  try { peek(); tdz = 'no error'; } catch (error) { tdz = error.constructor.name; }
  let list = ['x', 'y'];
  const frozen = { k: 'v' };
  var reassign;
  try { eval('frozen = 1'); reassign = 'no error'; } catch (error) { reassign = error.constructor.name; }
  return [tdz, peek(), frozen.k, reassign].join(',');
}
out(lexicalAfterLoop());

function loopBody() {
  var closures = [];
  for (var i = 0; i < 3; i++) {
    for (var j = 0; j < 1; j++) {}
    var item = [i];
    closures.push(function () { return item[0]; });
  }
  return closures.map(function (f) { return f(); }).join('');
}
out(loopBody());

function* generator() {
  for (var i = 0; i < 1; i++) {}
  var bag = [];
  bag.push(yield 'first');
  var more = { count: bag.length };
  bag.push(yield 'second');
  return bag.join('+') + ':' + more.count;
}
var it = generator();
out([it.next().value, it.next('a').value, it.next('b').value].join(','));

async function asynchronous() {
  for (var i = 0; i < 1; i++) {}
  var parts = [await 'p'];
  var extra = { q: await 'q' };
  return parts[0] + extra.q;
}

function withArguments() {
  for (var i = 0; i < 1; i++) {}
  var list = [arguments.length];
  return list[0] + arguments[0];
}
out(withArguments(10, 20));

function deletedInEval() {
  for (var i = 0; i < 1; i++) {}
  var kept = [7];
  return eval('kept[0] + (typeof undeclaredName)');
}
out(deletedInEval());

for (var top = 0; top < 1; top++) {}
var topLevel = [5];
out(globalThis.topLevel === topLevel);
out(Object.getOwnPropertyDescriptor(globalThis, 'topLevel').configurable);

asynchronous().then(function (value) {
  out(value);
  console.log(log.join('\n'));
});
