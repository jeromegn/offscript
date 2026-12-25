// Compiled for-of loops and array patterns over a plain Array keep a private
// iterator record. Everything user code can observe must stay as if an Array
// Iterator object had been created.
function check(name, actual, expected) {
  actual = JSON.stringify(actual); expected = JSON.stringify(expected);
  if (actual !== expected) throw new Error(name + ': ' + actual + ' instead of ' + expected);
}
function collect(source, step) { const out = []; for (const v of source) { out.push(v); if (step) step(v, out); } return out; }
function first(source) { const [a] = source; return a; }
function pair(source) { let a, b; [a, b] = source; return [a, b]; }
function skip(source) { const [, b] = source; return b; }
function rest(source) { const [a, ...others] = source; return [a, others]; }
const ArrayIteratorPrototype = Object.getPrototypeOf([][Symbol.iterator]());

function values() {
  check('cells', collect(['a', {}, null]), ['a', {}, null]);
  check('numbers', collect([1, 2.5, -3]), [1, 2.5, -3]);
  check('empty', collect([]), []);
  check('patterns', [first(['x', 'y']), pair(['x']), skip(['x', 'y']), rest(['x', 'y', 'z'])], ['x', ['x', null], 'y', ['x', ['y', 'z']]]);
  const hole = ['a', , 'c'];
  check('hole', collect(hole).map(v => v === undefined), [false, true, false]);
  const named = ['a', 'b']; named.extra = 1;
  check('named', collect(named), ['a', 'b']);
  const getter = ['a', 'b']; Object.defineProperty(getter, 1, { get() { return 'got'; } });
  check('getter', collect(getter), ['a', 'got']);
}

function mutation() {
  const grow = ['a']; check('grow', collect(grow, (v, out) => { if (out.length < 3) grow.push(v + out.length); }), ['a', 'a1', 'a12']);
  const shrink = ['a', 'b', 'c']; check('shrink', collect(shrink, () => { shrink.length = 1; }), ['a']);
  const boxed = [1, 2, 3]; check('boxed', collect(boxed, () => { boxed[2] = 'x'; }), [1, 2, 'x']);
  const later = ['a', 'b']; check('accessor during loop', collect(later, () => { Object.defineProperty(later, 1, { get() { return 'late'; }, configurable: true }); }), ['a', 'late']);
  // `next` is read once, before the first step.
  const next = ArrayIteratorPrototype.next;
  try {
    check('patched next', collect(['a', 'b'], () => { ArrayIteratorPrototype.next = () => { throw new Error('called'); }; }), ['a', 'b']);
  } finally { ArrayIteratorPrototype.next = next; }
}

function closing() {
  let calls = [];
  function leave(source) { for (const v of source) return v; }
  function fail(source) { for (const v of source) throw new Error('body ' + v); }
  check('no return', [leave(['a', 'b']), first(['a', 'b'])], ['a', 'a']);
  ArrayIteratorPrototype.return = function () {
    // The iterator is a real object, at the position the loop reached.
    calls.push([Object.getPrototypeOf(this) === ArrayIteratorPrototype, Object.keys(this).length, this.next()]);
    return {};
  };
  try {
    const at = [true, 0, { value: 'b', done: false }];
    check('return', leave(['a', 'b']), 'a'); check('return saw', calls, [at]); calls = [];
    check('pattern', first(['a', 'b']), 'a'); check('pattern saw', calls, [at]); calls = [];
    let message; try { fail(['a', 'b']); } catch (e) { message = e.message; }
    check('throw', message, 'body a'); check('throw saw', calls, [at]); calls = [];
    collect(['a']); pair([]); check('exhausted', calls, []);
    ArrayIteratorPrototype.return = () => { throw new Error('close'); };
    try { fail(['a']); } catch (e) { message = e.message; } check('body error wins', message, 'body a');
    try { leave(['a']); } catch (e) { message = e.message; } check('close error', message, 'close');
    ArrayIteratorPrototype.return = () => 1;
    try { leave(['a']); } catch (e) { message = e instanceof TypeError; } check('close result', message, true);
  } finally { delete ArrayIteratorPrototype.return; }
}

function* suspended(source) { for (const v of source) yield v; }
function* delegated(source) { yield* source; }
async function awaited(source) { const out = []; for (const v of source) out.push(await v); return out; }

for (let i = 0; i < 50; i++) { values(); closing(); check('generators', [[...suspended(['a', 'b'])], [...delegated(['a', 'b'])]], [['a', 'b'], ['a', 'b']]); }
const it = suspended(['a', 'b']); it.next(); check('generator return', it.return('r'), { value: 'r', done: true });
awaited(['a', Promise.resolve('b')]).then(out => {
  check('await', out, ['a', 'b']);
  // Last: patching `next` turns the array iteration protector off for good.
  mutation(); values(); closing();
  console.log('ok');
});
