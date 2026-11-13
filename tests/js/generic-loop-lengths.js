function same(actual, expected, label) {
  if (!Object.is(actual, expected)) throw new Error(label + ': ' + actual + ' != ' + expected);
}
function lengths(subject, turns, change) {
  let total = 0, i = 0;
  while (i < turns) {
    total += subject.length;
    if (change) change(i);
    i++;
  }
  return total;
}
function positiveLengths(subject, turns, change) {
  let count = 0, i = 0;
  while (i < turns) {
    if (0 < subject.length) count++;
    if (change) change(i);
    i++;
  }
  return count;
}
// Warm the function in tiered mode as well as exercising the eager unit.
for (let i = 0; i < 40; i++) {
  same(lengths('abc', 3), 9, 'primitive string');
  same(lengths([1, 2], 3), 6, 'array');
  same(lengths(new Uint8Array(4), 3), 12, 'byte view');
  same(positiveLengths(new Uint8Array(4), 3), 3, 'comparison length');
  same(positiveLengths('abc', 3), 3, 'comparison string length');
  same(positiveLengths([], 3), 0, 'comparison empty array length');
}
same(lengths(new String('wide\u1234'), 2), 10, 'boxed string');
same(lengths(new Uint32Array(5), 3), 15, 'wide view');
same(lengths({length: 1.5}, 2), 3, 'fractional ordinary length');
same(lengths({length: 'x'}, 3), '0xxx', 'nonnumeric ordinary length');
let gets = 0;
same(lengths({get length() { return ++gets; }}, 3), 6, 'getter every iteration');
same(gets, 3, 'getter count');
let buffer = new ArrayBuffer(4, {maxByteLength: 16});
let tracking = new Uint8Array(buffer);
same(lengths(tracking, 3, function(i) { if (i === 0) buffer.resize(2); if (i === 1) buffer.resize(6); }), 12, 'resized tracking view');
let fixed = new Uint16Array(buffer, 0, 3);
same(lengths(fixed, 3, function(i) { if (i === 0) buffer.resize(2); if (i === 1) buffer.resize(8); }), 6, 'fixed view becomes out of bounds and back');
let detached = new Uint8Array(4);
same(lengths(detached, 3, function(i) { if (i === 0) detached.buffer.transfer(); }), 4, 'detached view');
let resizedComparison = new ArrayBuffer(4, {maxByteLength: 8});
same(positiveLengths(new Uint8Array(resizedComparison), 3, function(i) {
  if (i === 0) resizedComparison.resize(0);
  if (i === 1) resizedComparison.resize(4);
}), 2, 'comparison reads resized length');
let detachedComparison = new Uint8Array(4);
same(positiveLengths(detachedComparison, 3, function(i) {
  if (i === 0) detachedComparison.buffer.transfer();
}), 1, 'comparison reads detached length');
let own = new Uint8Array(2);
Object.defineProperty(own, 'length', {get: function() { return 7; }, configurable: true});
same(lengths(own, 3), 21, 'own length overrides intrinsic');
delete own.length;
same(lengths(own, 3), 6, 'own override removed');
let direct = Uint8Array.prototype;
Object.defineProperty(direct, 'length', {value: 9, configurable: true});
same(lengths(own, 3), 27, 'intermediate prototype length');
delete direct.length;
let shared = Object.getPrototypeOf(direct);
let descriptor = Object.getOwnPropertyDescriptor(shared, 'length');
Object.defineProperty(shared, 'length', {get: function() { return 11; }, configurable: true});
same(lengths(own, 3), 33, 'replaced intrinsic getter');
Object.defineProperty(shared, 'length', descriptor);
same(lengths(own, 3), 6, 'restored intrinsic getter');
// Exercise the localized comparison entry's general typed-receiver tail too.
Object.defineProperty(own, 'length', {value: 0, configurable: true});
same(positiveLengths(own, 3), 0, 'comparison own length override');
delete own.length;
Object.defineProperty(direct, 'length', {value: 0, configurable: true});
same(positiveLengths(own, 3), 0, 'comparison intermediate prototype override');
delete direct.length;
Object.defineProperty(shared, 'length', {get: function() { return 0; }, configurable: true});
same(positiveLengths(own, 3), 0, 'comparison intrinsic getter replacement');
Object.defineProperty(shared, 'length', descriptor);
same(positiveLengths(own, 3), 3, 'comparison restored intrinsic getter');
let proxyGets = 0;
let proxy = new Proxy({length: 3}, {get: function(target, key) { proxyGets++; return target[key]; }});
same(lengths(proxy, 3), 9, 'proxy receiver');
same(proxyGets, 3, 'proxy trap count');
same(positiveLengths(proxy, 3), 3, 'comparison proxy fallback');
same(proxyGets, 6, 'comparison proxy trap count');
same(lengths(new DataView(new ArrayBuffer(4)), 1), NaN, 'DataView has no length');
same(positiveLengths(new DataView(new ArrayBuffer(4)), 1), 0, 'comparison DataView length');
for (let value of [null, undefined]) {
  let threw = false;
  try { lengths(value, 1); } catch (error) { threw = error instanceof TypeError; }
  same(threw, true, 'nullish receiver throws');
  threw = false;
  try { positiveLengths(value, 1); } catch (error) { threw = error instanceof TypeError; }
  same(threw, true, 'comparison nullish receiver throws');
}
console.log('generic loop lengths ok');
