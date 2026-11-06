function loopChecks() {
  var object = {}, saved = [];
  for (object.value of [1, 2, 3]) saved.push(object.value);
  if (saved.join(',') !== '1,2,3') throw Error('assignment head');
  var values = [];
  for (let [a, b = a + 1] of [[2], [4]]) values.push(() => a + b);
  if (values[0]() !== 5 || values[1]() !== 9) throw Error('pattern capture');
  let tdz = [1];
  try { for (let tdz of tdz) {} throw Error('missing TDZ'); }
  catch (error) { if (!(error instanceof ReferenceError)) throw error; }
  var closed = 0;
  var iterator = { [Symbol.iterator]() { return this; }, next() { return { value: 1, done: false }; }, return() { closed++; return {}; } };
  outer: for (var i of [1, 2]) {
    for (var value of iterator) { if (i === 1) continue outer; break outer; }
  }
  if (closed !== 2) throw Error('labelled close');
  function leave() { for (var value of iterator) return value + 2; }
  if (leave() !== 3 || closed !== 3) throw Error('return close');
  var nextFailure = { [Symbol.iterator]() { return this; }, next() { throw 7; }, return() { throw Error('must not close next'); } };
  try { for (var value of nextFailure) {} } catch (error) { if (error !== 7) throw error; }
}
for (var i = 0; i < 4; i++) loopChecks();
print('native for-of ok');
