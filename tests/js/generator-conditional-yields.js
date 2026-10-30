// Several conditional yields in one generator body: code after an `if` that
// contains a yield is shared with the earlier yields' continuations, so every
// continuation must declare the temporaries the later yields use.
function check(actual, expected, label) {
  if (JSON.stringify(actual) !== JSON.stringify(expected)) {
    throw new Error(label + ': ' + JSON.stringify(actual));
  }
}

function* three(n) {
  if (n > 0) { yield 1; }
  if (n > 1) { yield 2; }
  if (n > 2) { yield 3; }
}
check([...three(0)], [], 'zero');
check([...three(1)], [1], 'one');
check([...three(2)], [1, 2], 'two');
check([...three(3)], [1, 2, 3], 'three');

// Array destructuring through an overridden Array.prototype iterator.
const original = Array.prototype[Symbol.iterator];
Array.prototype[Symbol.iterator] = function* () {
  if (this.length > 0) { yield this[0]; }
  if (this.length > 1) { yield this[1]; }
  if (this.length > 2) { yield 42; }
};
let calls = 0;
const f = ([x, y, z]) => {
  check([x, y, z], [1, 2, 42], 'destructured');
  calls++;
};
f([1, 2, 3]);
Array.prototype[Symbol.iterator] = original;
check(calls, 1, 'calls');

// The same shape with await.
async function awaited(n) {
  const out = [];
  if (n > 0) { out.push(await 1); }
  if (n > 1) { out.push(await 2); }
  if (n > 2) { out.push(await 3); }
  return out;
}
let result;
awaited(3).then((value) => { result = value; });
__fsDrain();
check(result, [1, 2, 3], 'await');
print('conditional yields ok');
