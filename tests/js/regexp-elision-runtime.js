// The RegExp analysis (docs/regexp-elision.md) trusts the runtime preludes
// not to read a property whose key user code can choose. These are the
// paths that once did.
function check(value, label) { if (!value) throw new Error(label); }

// Built-in iteration and species lookups use the intrinsic symbols, even
// after globalThis.Symbol is replaced without naming it.
var intrinsicSymbol = Symbol;
var probed = [];
String.prototype.probeIterator = function () { probed.push('iterator'); return [].values(); };
function Probe(executor) { probed.push('species'); return new Promise(executor); }
Object.assign(globalThis, JSON.parse('{"Symbol": {"iterator": "probeIterator", "species": "Probe"}}'));
check(Symbol !== intrinsicSymbol, 'Symbol was replaced');

var set = new Set('ab');
check(set.size === 2 && set.has('a') && set.has('b'), 'Set iterates the string');
var map = new Map([['k', 1]]);
check(map.get('k') === 1, 'Map iterates its entries');
var promise = Promise.resolve(1);
promise.constructor = { Probe: Probe };
var chained = promise.then(function (value) { return value; });
check(Object.getPrototypeOf(chained) === Promise.prototype, 'then keeps the intrinsic species');
Promise.all(['a']).then(function (values) { check(values[0] === 'a', 'Promise.all iterates'); });
var flattened = [1].values().flatMap(function () { return new String('xy'); }).toArray();
check(flattened.join() === 'x,y', 'Iterator.prototype.flatMap iterates the mapper result');
check(probed.length === 0, 'the runtime read a key from the replaced Symbol: ' + probed.join());
globalThis.Symbol = intrinsicSymbol;
delete String.prototype.probeIterator;

// The collection installer is not a global helper.
check(typeof __fsCollectionMethods === 'undefined', 'collection installer is reachable');
check(Object.keys(globalThis).indexOf('__fsCollectionMethods') < 0, 'collection installer is enumerable');
var mapNext = Object.getOwnPropertyDescriptor(Map.prototype, 'get');
check(mapNext && !mapNext.enumerable && mapNext.writable && mapNext.configurable, 'Map methods keep their descriptors');

// JSON's methods are not enumerable.
check(Object.keys(JSON).length === 0, 'JSON methods are enumerable: ' + Object.keys(JSON));
['parse', 'stringify'].forEach(function (name) {
  var descriptor = Object.getOwnPropertyDescriptor(JSON, name);
  check(descriptor && !descriptor.enumerable && descriptor.writable && descriptor.configurable, 'JSON.' + name + ' descriptor');
});
check(JSON.stringify({ a: [1, 'x'] }) === '{"a":[1,"x"]}', 'JSON.stringify still works');
check(JSON.parse('{"a":2}').a === 2, 'JSON.parse still works');
print('ok');
