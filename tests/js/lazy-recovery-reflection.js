function check(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + actual + ' !== ' + expected);
}
// Non-ASCII text before and inside the function exercises UTF-16 source spans.
var unicodePrefix = 'π😀';
function lazyMetadata(a, b = 7, ...rest) { /* π😀 */ return a + b + rest.length; }
var source = 'function lazyMetadata(a, b = 7, ...rest) { /* π😀 */ return a + b + rest.length; }';
var alias = lazyMetadata, prototype = lazyMetadata.prototype;
var keyMap = new Map([[lazyMetadata, 'map']]);
var weak = new WeakMap([[lazyMetadata, 'weak']]);
check(lazyMetadata.name, 'lazyMetadata', 'name before first call');
check(lazyMetadata.length, 1, 'length before first call');
check(lazyMetadata.toString(), source, 'source before first call');
lazyMetadata.extra = { value: 11 };
var extra = lazyMetadata.extra;
Object.defineProperty(lazyMetadata, 'name', { value: 'renamed', configurable: true });
Object.defineProperty(lazyMetadata, 'length', { value: 9, configurable: true });
check(alias(3), 10, 'first call');
check(lazyMetadata(1, 2, 3, 4), 5, 'later call');
check(alias === lazyMetadata, true, 'alias identity after healing');
check(keyMap.get(alias) + weak.get(alias), 'mapweak', 'collection keys after healing');
check(lazyMetadata.name + ':' + lazyMetadata.length, 'renamed:9', 'modified reflection survives healing');
check(lazyMetadata.extra === extra && lazyMetadata.prototype === prototype, true, 'property identity survives healing');
check(lazyMetadata.toString(), source, 'source after first call');
var descriptor = Object.getOwnPropertyDescriptor(lazyMetadata, 'length');
check(!descriptor.writable && !descriptor.enumerable && descriptor.configurable, true, 'length descriptor');

var object = {
  method(value) { return value * 2; },
  get answer() { return 42; }
};
var method = object.method, getter = Object.getOwnPropertyDescriptor(object, 'answer').get;
check(method.name + ':' + method.length, 'method:1', 'method metadata');
check(method.toString(), 'method(value) { return value * 2; }', 'method source before');
check(getter.name + ':' + getter.length, 'get answer:0', 'getter metadata');
check(object.method(4) + object.answer, 50, 'method and getter first calls');
check(object.method === method && Object.getOwnPropertyDescriptor(object, 'answer').get === getter, true, 'method/getter identity');
check(method.toString(), 'method(value) { return value * 2; }', 'method source after');
print('lazy recovery reflection ok');
