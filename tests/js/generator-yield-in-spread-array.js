// A yield nested inside an array literal with spread elements. The suspension
// point sits in a protected region whose rewritten body ends in a tail call;
// the later yield must not count a value for that region.
function check(actual, expected, label) {
  if (JSON.stringify(actual) !== JSON.stringify(expected)) {
    throw new Error(label + ': ' + JSON.stringify(actual));
  }
}

function* single() {
  yield [...yield];
}
let it = single();
it.next(false);
check(it.next(['a', 'b', 'c']).value, ['a', 'b', 'c'], 'single');

function* multiple() {
  yield [...yield, ...yield, 'end'];
}
it = multiple();
it.next();
it.next([1]);
check(it.next([2, 3]).value, [1, 2, 3, 'end'], 'multiple');

function* assigned() {
  const copy = [0, ...(yield 'first')];
  return copy;
}
it = assigned();
check(it.next().value, 'first', 'first yield');
check(it.next([7, 8]).value, [0, 7, 8], 'return value');
print('yield in spread array ok');
