// Array spread and for-of see a write to %ArrayIteratorPrototype%.next made
// after they already ran on the fast path (array-iteration-protector.js).
function show(label, value) { console.log(label + ': ' + JSON.stringify(value)); }
show('before', [...[1, 2], 3]);
var ArrayIteratorPrototype = Object.getPrototypeOf([][Symbol.iterator]());
var originalNext = ArrayIteratorPrototype.next;
ArrayIteratorPrototype.next = function () {
  var r = originalNext.call(this);
  if (!r.done) r.value = r.value * 10;
  return r;
};
show('patched spread', [...[1, 2]]);
var sum = 0; for (var n of [1, 2, 3]) sum += n; show('patched for-of', sum);
var [x, y] = [4, 5]; show('patched destructure', [x, y]);
show('patched call spread', Math.max(...[1, 2]));
ArrayIteratorPrototype.next = originalNext;
show('restored', [...[1, 2]]);
