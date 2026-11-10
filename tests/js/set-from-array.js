// new Set(array) reading an Array's storage directly when nothing can
// observe the iteration, and through the iterator otherwise.
function show(label, value) { console.log(label + ': ' + JSON.stringify(value)); }
function items(s) { return [...s].map(function (v) { return Object.is(v, -0) ? '-0' : String(v); }); }
show('numbers', items(new Set([1, 2, 2, -0, 0, NaN, NaN, 1.5])));
show('holes', items(new Set([1, , 3, , 1])));
show('number holes', items(new Set(new Array(3))));
show('mixed', items(new Set(['a', 1, 'a', null, undefined, true])));
var o = {}; show('objects', [new Set([o, o, {}]).size]);
var withProp = [1, 2]; withProp.extra = 1;
show('own property', items(new Set(withProp)));
var sub = Object.setPrototypeOf([7, 8], Array.prototype);
show('reset prototype', items(new Set(sub)));
class S2 extends Set { add(v) { return super.add('sub:' + v); } }
show('subclass add', items(new S2([1, 2])));
var add = Set.prototype.add; var calls = 0;
Set.prototype.add = function (v) { calls++; return add.call(this, v); };
show('patched add', [items(new Set([4, 5])), calls]);
Set.prototype.add = add;
var values = Array.prototype[Symbol.iterator];
Array.prototype[Symbol.iterator] = function* () { yield 'it'; };
show('patched iterator', items(new Set([1, 2])));
Array.prototype[Symbol.iterator] = values;
show('restored', items(new Set([3])));
