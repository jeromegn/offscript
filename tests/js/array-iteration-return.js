// Destructuring that stops before an Array iterator is done calls
// IteratorClose, which reads "return" through the iterator's prototype
// chain: a method added anywhere on the chain later must run.
function show(label, value) { console.log(label + ': ' + JSON.stringify(value)); }
var log = [];
function take(a) { var [x] = a; return x; }
show('before', [take([1, 2]), take([3, 4])]);
var ArrayIteratorPrototype = Object.getPrototypeOf([][Symbol.iterator]());
var IteratorPrototype = Object.getPrototypeOf(ArrayIteratorPrototype);
IteratorPrototype.return = function () { log.push('iterator return'); return {}; };
show('on %IteratorPrototype%', [take([1, 2]), log]);
delete IteratorPrototype.return;
show('removed', [take([1, 2]), log.length]);
Object.defineProperty(Object.prototype, 'return', {
  configurable: true,
  get: function () { log.push('getter'); return undefined; }
});
show('getter on Object.prototype', [take([5, 6]), log]);
delete Object.prototype.return;
ArrayIteratorPrototype.return = function () { log.push('array iterator return'); return {}; };
for (var v of [7, 8]) { break; }
show('for-of break', log);
delete ArrayIteratorPrototype.return;
var it = [1, 2][Symbol.iterator]();
it.return = function () { log.push('own return'); return {}; };
var proto = Object.create(ArrayIteratorPrototype);
show('closed', [take([9, 9]), log.length]);
// A done iterator is not closed.
ArrayIteratorPrototype.return = function () { log.push('done?'); return {}; };
var [a, b] = [1, 2];
var [c, d, e] = [1, 2];
show('exhausted', [a, b, c, d, e, log]);
