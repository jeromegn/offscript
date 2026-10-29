// Static fields (public, computed and private) of a class declared inside a
// generator that suspends later. The initializer runs in a protected region
// that is split at suspension points, so the operands of the defining call
// must be pushed only after it completes.
function check(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + String(actual));
}

function* plain() {
  class C { static x = 1; static #y = 2; static y() { return C.#y; } }
  yield 'declared';
  return C.x + C.y();
}
let it = plain();
check(it.next().value, 'declared', 'first');
check(it.next().value, 3, 'plain result');

function* computed() {
  const C = class {
    [yield 'instance key'] = 'instance';
    static [yield 'static key'] = 'static';
  };
  return [new C()[10], C[20]];
}
it = computed();
check(it.next().value, 'instance key', 'instance key');
check(it.next(10).value, 'static key', 'static key');
const result = it.next(20).value;
check(result[0], 'instance', 'instance field');
check(result[1], 'static', 'static field');
print('generator class static fields ok');
