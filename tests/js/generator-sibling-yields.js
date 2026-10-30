// Suspensions in sibling statements: the code after a conditional suspension
// is copied into its continuation, and splitting either copy later must not
// rewrite the other one.
function check(value, label) { if (!value) throw new Error(label); }
function* pick() {
  if (this.length > 0) { yield this[0]; }
  if (this.length > 1) { yield this[1]; }
  if (this.length > 2) { yield 42; }
}
function all(iterator) {
  var out = [];
  for (var step = iterator.next(); !step.done; step = iterator.next()) out.push(step.value);
  return out.join();
}
check(all(pick.call([1, 2, 3])) === '1,2,42', 'all branches');
check(all(pick.call([1])) === '1', 'first branch only');
check(all(pick.call([])) === '', 'no branch');

function* guarded(flags) {
  try {
    if (flags & 1) yield 'a';
  } catch (error) {
    if (flags & 2) yield 'caught';
  }
  if (flags & 4) yield 'b';
}
check(all(guarded(5)) === 'a,b', 'try then sibling');
var it = guarded(7);
it.next();
check(JSON.stringify(it.throw('x')) === '{"value":"caught","done":false}', 'catch branch');
check(JSON.stringify(it.next()) === '{"value":"b","done":false}', 'sibling after catch');
console.log('generator sibling yields ok');
