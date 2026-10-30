// Numeric locals of async functions keep JS semantics across awaits and in
// try/catch/finally regions, whether or not they are stored unboxed.
var log = [];
async function work(n) {
  var sum = 0, before;
  log.push(typeof before);
  for (var i = 0; i < n; i++) {
    await undefined;
    for (var j = 0; j < 4; j++) sum += j * i;
  }
  var zero = -0;
  await null;
  log.push(1 / zero);
  var changes = 1;
  await null;
  changes = 'a' + changes;
  log.push(changes);
  var counted = 0, caught = 0;
  for (var k = 0; k < 5; k++) {
    try {
      counted += k;
      if (k === 3) throw new Error('three');
      await k;
    } catch (error) {
      caught += k * 10;
    } finally {
      counted += 0.5;
    }
  }
  var late;
  if (n < 0) late = 1;
  await null;
  log.push(late);
  return [sum, counted, caught];
}
work(10).then(function (result) {
  log.push(result.join(' '));
  console.log(log.join(','));
});
