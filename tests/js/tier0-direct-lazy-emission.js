// Cold descriptors retain reflection; factories retain mutable shared bindings
// when their children emit bytecode independently or later tier up.
function cold(a, b = 2) { throw new Error('cold body executed'); }
if (cold.name !== 'cold' || cold.length !== 1 || !cold.toString().includes('cold body executed')) {
  throw new Error('cold reflection');
}
function factory(seed) {
  var value = seed;
  function add(step) { value += step; return value; }
  let read = () => value;
  return { add, read };
}
var first = factory(3);
var second = factory(20);
print([first.add(2), first.read(), second.add(4), second.read()].join(' '));
print([first.add(1), first.read(), second.add(1), second.read()].join(' '));
var arrowFactory = a => b => a + b;
var arrow = arrowFactory(7);
print([arrow(2), arrow(3), arrowFactory(20)(1)].join(' '));
function defaults({ x = 2 } = {}, ...tail) { return x + tail.length; }
print([defaults(), defaults({x: 8}, 1, 2)].join(' '));
var object = { sum(a, b) { return a + b; } };
print([object.sum(1, 2), object.sum(4, 5)].join(' '));
function* values(a) { yield a; return a + 1; }
var iterator = values(6);
print([iterator.next().value, iterator.next().value].join(' '));
print('direct lazy emission ok');
