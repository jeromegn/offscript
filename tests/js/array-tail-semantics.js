function check(value, label) { if (!value) throw new Error(label); }

// A dense element of an array in the prototype chain is read by named and computed access.
var inheritedBase = [1];
var inherited = Object.create(inheritedBase);
var key = 0;
check(inherited[0] === 1 && inherited[key] === 1 && inherited['0'] === 1, 'inherited dense element read');

// propertyIsEnumerable reports dense elements as enumerable own properties.
var dense = [101];
check(dense.propertyIsEnumerable(0) === true, 'dense element is enumerable');
check(Object.prototype.propertyIsEnumerable.call([7], '0') === true, 'call form on array element');

// Internal bookkeeping in sort and unshift never reaches an inherited index setter.
var setterCalls = [];
Object.defineProperty(Object.prototype, '2', {
  get: function () { setterCalls.push('get'); return 4; },
  set: function (v) { setterCalls.push('set ' + v); },
  configurable: true
});
var sorted = [undefined, 3, , 2, undefined, , 1];
sorted.sort(function (a, b) { return b - a; });
check(sorted.length === 7 && setterCalls.length < 100, 'sort completes without re-entering the setter');
delete Object.prototype[2];

// unshift with no items writes only the length, so a large array-like returns quickly.
var arrayLike = { length: 2 ** 53 - 1 };
Array.prototype.unshift.call(arrayLike);
check(arrayLike.length === 2 ** 53 - 1, 'unshift with no items keeps the length');

// Array.prototype is an array exotic object: an index raises its length.
Array.prototype[2] = 42;
check(Array.prototype.length === 3, 'Array.prototype length follows an index store');
delete Array.prototype[2];

// Computed reads through a proxy use the key text for large indices.
var seenKeys = [];
var proxy = new Proxy({ 9007199254740990: 'top' }, {
  get: function (target, property) { seenKeys.push(String(property)); return target[property]; }
});
var top = proxy[9007199254740990];
check(top === 'top', 'proxy read of a large index');
check(seenKeys[0] === '9007199254740990', 'proxy get receives the large index key');
