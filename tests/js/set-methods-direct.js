// Set methods with a set-like argument: the direct case (two plain Sets) and
// every way out of it, compared value by value and in order.
function show(label, value) {
  if (value instanceof Set) console.log(label + ': Set{' + Array.from(value).map(String).join(',') + '} ' + (Object.getPrototypeOf(value) === Set.prototype));
  else console.log(label + ': ' + value);
}
function attempt(label, f) { try { show(label, f()); } catch (e) { console.log(label + ': ' + e.name); } }
var methods = ['union', 'intersection', 'difference', 'symmetricDifference', 'isSubsetOf', 'isSupersetOf', 'isDisjointFrom'];
var cases = [
  [[1, 2, 3, 4], [3, 4, 5, 6]], [[1, 2], [2, 1, 0, -1]], [[5, 4, 3, 2, 1], [1, 3]], [[], [1]], [[1], []],
  [[NaN, 0, 'a', 'b'], [-0, NaN, 'b', 'c']], [[1, 2, 3], [1, 2, 3]], [[3, 1, 2], [2, 3, 1, 4]]
];
for (var c = 0; c < cases.length; c++) {
  for (var m = 0; m < methods.length; m++) {
    show(methods[m] + ' ' + c, new Set(cases[c][0])[methods[m]](new Set(cases[c][1])));
  }
}
var a = new Set([1, 2, 3]);
for (var m = 0; m < methods.length; m++) show(methods[m] + ' self', a[methods[m]](a));
var obj = {}; var big = new Set(); for (var k = 0; k < 40; k++) big.add(k % 2 ? k : 'k' + k);
big.delete(5); big.delete('k6'); big.add(obj);
show('big union', new Set([obj, 1000, 3]).union(big).size);
show('big intersection', big.intersection(new Set([obj, 7, 'k8', 'k6'])));
show('big difference', big.difference(new Set(Array.from(big).slice(2))));
// Set-likes and observable steps.
var log = [];
var setLike = { get size() { log.push('size'); return 2; }, get has() { log.push('has'); return function (v) { return v === 1; }; }, get keys() { log.push('keys'); return function () { var i = 0; return { next: function () { log.push('next'); return i < 2 ? { value: i++, done: false } : { done: true }; } }; }; } };
show('union set-like', new Set([5]).union(setLike)); show('log', log.join());
log = []; show('isSubsetOf set-like', new Set([1]).isSubsetOf(setLike)); show('log', log.join());
attempt('bad size', function () { return new Set([1]).union({ size: NaN, has: function () {}, keys: function () {} }); });
attempt('negative size', function () { return new Set([1]).union({ size: -1, has: function () {}, keys: function () {} }); });
attempt('no has', function () { return new Set([1]).intersection({ size: 1, keys: function () {} }); });
attempt('not object', function () { return new Set([1]).union([1, 2]); });
attempt('array receiver', function () { return Set.prototype.union.call([1], new Set()); });
attempt('map argument', function () { return new Set([1, 2]).intersection(new Map([[1, 'x']])); });
var own = new Set([2, 3]); own.has = function (v) { return v === 3; };
show('own has', new Set([1, 2, 3]).intersection(own));
class S2 extends Set {}
show('subclass argument', new Set([1, 2]).union(new S2([3])));
show('subclass receiver', Object.getPrototypeOf(new S2([1]).union(new Set([2]))) === Set.prototype);
var saved = Set.prototype.keys;
Set.prototype.keys = function () { log.push('patched keys'); return saved.call(this); };
log = []; show('patched keys', new Set([1]).union(new Set([2]))); show('log', log.join());
Set.prototype.keys = saved;
var savedNext = Object.getPrototypeOf(new Set().values()).next;
Object.getPrototypeOf(new Set().values()).next = function () { var r = savedNext.call(this); if (!r.done) r.value = r.value * 10; return r; };
show('patched next', new Set([1]).union(new Set([2])));
Object.getPrototypeOf(new Set().values()).next = savedNext;
var sizeDesc = Object.getOwnPropertyDescriptor(Set.prototype, 'size');
Object.defineProperty(Set.prototype, 'size', { get: function () { return 0; }, configurable: true });
show('patched size', new Set([1, 2]).isSubsetOf(new Set([1])));
Object.defineProperty(Set.prototype, 'size', sizeDesc);
show('restored size', new Set([1, 2]).isSubsetOf(new Set([1])));
show('names', methods.map(function (n) { return Set.prototype[n].name + '/' + Set.prototype[n].length; }).join(' '));
