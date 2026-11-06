// Sibling and descendant references share capture records, while shadowed
// declarations and separate invocations keep independent environment cells.
let globalCapture = 7;
function makeCaptureBuilder(seed) {
  let shared = seed;
  return function build(offset) {
    let local = offset;
    function one() { return [shared, local, globalCapture, Math.abs(-1)]; }
    function two() { return () => [shared, local, globalCapture]; }
    function nested() {
      let local = 99;
      function left() { return [shared, local, globalCapture]; }
      function right() { return () => [shared, local, globalCapture]; }
      return [left, right()];
    }
    function mutate(delta) { shared += delta; local += 2 * delta; }
    return { one, two: two(), nested: nested(), mutate };
  };
}
function expect(actual, expected) {
  if (actual.join(',') !== expected) throw new Error(actual + ' != ' + expected);
}
let builder = makeCaptureBuilder(10);
let a = builder(1), b = builder(2), independent = makeCaptureBuilder(30)(4);
for (let i = 0; i < 8; i++) {
  expect(a.one(), '10,1,7,1');
  expect(a.two(), '10,1,7');
  expect(a.nested[0](), '10,99,7');
  expect(a.nested[1](), '10,99,7');
  expect(b.two(), '10,2,7');
}
a.mutate(3);
globalCapture = 11;
expect(a.one(), '13,7,11,1');
expect(a.two(), '13,7,11');
expect(a.nested[0](), '13,99,11');
expect(a.nested[1](), '13,99,11');
expect(b.one(), '13,2,11,1');
expect(b.two(), '13,2,11');
expect(independent.one(), '30,4,11,1');
print('shared capture ancestors ok');
