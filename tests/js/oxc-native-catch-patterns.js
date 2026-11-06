function check(ok) { if (!ok) throw new Error('oxc catch pattern'); }
function objectPattern() {
  var saved, named;
  try { throw { a: 1, extra: 3 }; }
  catch ({ a, b = a + 1, fn = function () {}, ...rest }) {
    saved = () => [a, b, rest.extra]; named = fn.name;
  }
  check(saved().join(',') === '1,2,3' && named === 'fn');
  var tdz = false;
  try { try { throw {}; } catch ({ a = b, b = 1 }) {} }
  catch (e) { tdz = e instanceof ReferenceError; }
  check(tdz);
}
function arrayPattern() {
  var closed = 0;
  var iterable = { [Symbol.iterator]() { return { next() { return { value: 7, done: false }; }, return() { closed++; return {}; } }; } };
  try { throw iterable; } catch ([a]) { check(a === 7); }
  check(closed === 1);
  var finalized = false, caught = false;
  try { try { throw null; } catch ({ a }) {} finally { finalized = true; } }
  catch (e) { caught = e instanceof TypeError; }
  check(caught && finalized);
}
function* suspended() {
  try { throw {}; }
  catch ({ a = yield 3, b = a + 1 }) { return () => [a, b]; }
}
for (var i = 0; i < 4; i++) {
  objectPattern(); arrayPattern();
  var g = suspended();
  check(g.next().value === 3);
  var r = g.next(7);
  check(r.done && r.value().join(',') === '7,8');
}
print('oxc catch patterns ok');
