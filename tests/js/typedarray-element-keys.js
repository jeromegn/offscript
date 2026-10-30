// Typed-array element access through computed keys whose types are only known
// at run time (array elements, parameters, globals), and named reads.
function check(value, label) { if (!value) throw new Error(label); }
function same(actual, expected, label) {
    if (!Object.is(actual, expected)) throw new Error(label + ': ' + String(actual) + ' !== ' + String(expected));
}
function read(target, key) { return target[key]; }
function write(target, key, value) { target[key] = value; return target; }

// Canonical numeric keys never reach the prototype chain, even when it has a
// property with the same name; other names do.
var poisoned = ['1.5', '-1', '-0', '4', 'NaN', 'Infinity', '-Infinity', '1e+21'];
for (var p = 0; p < poisoned.length; p++) {
    Object.defineProperty(Object.prototype, poisoned[p], {
        get: function() { throw new Error('prototype getter reached'); },
        set: function() { throw new Error('prototype setter reached'); },
        configurable: true
    });
}
Object.prototype.N = 'ordinary N';
Object.prototype['01'] = 'ordinary 01';

var f = new Float64Array([1.5, 2.5, 3.5, 4.5]);
var numberKeys = [0, 1, 3, -0, 4, -1, 1.5, NaN, Infinity, -Infinity, 2147483647, 2147483648, 4294967296, 9007199254740992, 1e21];
var expected = [1.5, 2.5, 4.5, 1.5, undefined, undefined, undefined, undefined, undefined, undefined, undefined, undefined, undefined, undefined, undefined];
for (var i = 0; i < numberKeys.length; i++) {
    same(read(f, numberKeys[i]), expected[i], 'Float64Array number key ' + i);
    same(f[numberKeys[i]], expected[i], 'Float64Array inline number key ' + i);
}
var stringKeys = ['0', '3', '-0', '4', '1.5', 'NaN', 'Infinity', '-Infinity', '1e+21', '01', 'N'];
var stringExpected = [1.5, 4.5, undefined, undefined, undefined, undefined, undefined, undefined, undefined, 'ordinary 01', 'ordinary N'];
for (var s = 0; s < stringKeys.length; s++) {
    same(read(f, stringKeys[s]), stringExpected[s], 'Float64Array string key ' + stringKeys[s]);
}
same(f.NaN, undefined, 'named NaN is an invalid index');
same(f.Infinity, undefined, 'named Infinity is an invalid index');
same(f.N, 'ordinary N', 'named N is ordinary');
f.NaN = 1;
f.Infinity = 2;
f['-0'] = 3;
f['1.5'] = 4;
same(Object.keys(f).length, 4, 'canonical numeric names create no properties');
same(f[0], 1.5, 'invalid canonical stores leave elements');

// Writes with invalid numeric keys still convert the value exactly once and
// store nothing; -0 writes element 0.
var conversions = 0;
var counted = { valueOf: function() { conversions++; return 7; } };
for (var w = 0; w < numberKeys.length; w++) {
    var target = new Int16Array(4);
    conversions = 0;
    write(target, numberKeys[w], counted);
    same(conversions, 1, 'value converted once for key ' + w);
    var stored = expected[w] === undefined ? -1 : [0, 1, 3, 0][w];
    for (var e = 0; e < 4; e++) same(target[e], e === stored ? 7 : 0, 'store for key ' + w + ' element ' + e);
    check(!Object.prototype.hasOwnProperty.call(target, String(numberKeys[w])) || expected[w] !== undefined, 'no own property for key ' + w);
}
for (var q = 0; q < poisoned.length; q++) delete Object.prototype[poisoned[q]];
delete Object.prototype.N;
delete Object.prototype['01'];

// Conversions of stored values, through dynamic keys.
var kinds = [Int8Array, Uint8Array, Uint8ClampedArray, Int16Array, Uint16Array, Int32Array, Uint32Array, Float32Array, Float64Array];
var inputs = [300, -129.7, 0.5, 1.5, 2.5, -0, NaN, Infinity, -Infinity, 4294967297, 1e300, '12', true, null, undefined];
var results = {
    Int8Array: [44, 127, 0, 1, 2, 0, 0, 0, 0, 1, 0, 12, 1, 0, 0],
    Uint8Array: [44, 127, 0, 1, 2, 0, 0, 0, 0, 1, 0, 12, 1, 0, 0],
    Uint8ClampedArray: [255, 0, 0, 2, 2, 0, 0, 255, 0, 255, 255, 12, 1, 0, 0],
    Int16Array: [300, -129, 0, 1, 2, 0, 0, 0, 0, 1, 0, 12, 1, 0, 0],
    Uint16Array: [300, 65407, 0, 1, 2, 0, 0, 0, 0, 1, 0, 12, 1, 0, 0],
    Int32Array: [300, -129, 0, 1, 2, 0, 0, 0, 0, 1, 0, 12, 1, 0, 0],
    Uint32Array: [300, 4294967167, 0, 1, 2, 0, 0, 0, 0, 1, 0, 12, 1, 0, 0],
    Float32Array: [300, Math.fround(-129.7), 0.5, 1.5, 2.5, -0, NaN, Infinity, -Infinity, 4294967296, Infinity, 12, 1, 0, NaN],
    Float64Array: [300, -129.7, 0.5, 1.5, 2.5, -0, NaN, Infinity, -Infinity, 4294967297, 1e300, 12, 1, 0, NaN]
};
for (var k = 0; k < kinds.length; k++) {
    var view = new kinds[k](inputs.length);
    for (var n = 0; n < inputs.length; n++) write(view, n, inputs[n]);
    var name = kinds[k].name;
    for (var m = 0; m < inputs.length; m++) same(read(view, m), results[name][m], name + ' stores input ' + m);
}

// BigInt arrays read BigInts and reject Numbers, even for invalid indices.
var big = new BigInt64Array(2);
write(big, 1, -5n);
same(read(big, 1), -5n, 'BigInt64Array read');
same(read(new BigUint64Array([2n ** 64n - 1n]), 0), 2n ** 64n - 1n, 'BigUint64Array read');
var threw = false;
try { write(big, 7, 1); } catch (error) { threw = error instanceof TypeError; }
check(threw, 'BigInt64Array rejects a Number value for an invalid index');

// Detached and out-of-bounds views read undefined and ignore writes; tracking
// views follow the buffer.
var buffer = new ArrayBuffer(16);
var detached = new Float64Array(buffer);
write(detached, 0, 9);
buffer.transfer();
same(read(detached, 0), undefined, 'detached read');
same(detached.length, 0, 'detached length');
conversions = 0;
write(detached, 0, counted);
same(conversions, 1, 'detached write converts the value');

var resizable = new ArrayBuffer(16, { maxByteLength: 32 });
var fixed = new Int32Array(resizable, 4, 2);
var tracking = new Int32Array(resizable, 8);
write(fixed, 1, 5);
same(read(tracking, 0), 5, 'views alias');
resizable.resize(8);
same(read(fixed, 0), undefined, 'fixed view out of bounds');
same(fixed.length, 0, 'fixed view length out of bounds');
same(tracking.length, 0, 'tracking view length at its offset');
resizable.resize(24);
same(read(fixed, 1), 0, 'fixed view back in bounds');
same(tracking.length, 4, 'tracking view grows');
write(tracking, 3, 11);
same(read(new Int32Array(resizable), 5), 11, 'tracking write');

// Named reads: length follows its prototype chain.
var a = new Float64Array(5);
var TypedArrayPrototype = Object.getPrototypeOf(Float64Array.prototype);
var lengthDescriptor = Object.getOwnPropertyDescriptor(TypedArrayPrototype, 'length');
same(a.length, 5, 'length');
same(a.byteLength, 40, 'byteLength');
same(a.BYTES_PER_ELEMENT, 8, 'BYTES_PER_ELEMENT');
Object.defineProperty(Float64Array.prototype, 'length', { value: 42, configurable: true });
same(a.length, 42, 'prototype length data property');
same(new Int8Array(3).length, 3, 'other kinds unaffected');
delete Float64Array.prototype.length;
Object.defineProperty(a, 'length', { value: 7, configurable: true });
same(a.length, 7, 'own length');
delete a.length;
Object.defineProperty(TypedArrayPrototype, 'length', { get: function() { return this === a ? 'patched' : 'other'; }, configurable: true });
same(a.length, 'patched', 'replaced getter');
delete TypedArrayPrototype.length;
same(a.length, undefined, 'deleted getter');
Object.defineProperty(TypedArrayPrototype, 'length', lengthDescriptor);
same(a.length, 5, 'restored getter');
class Sub extends Float64Array {}
same(new Sub(9).length, 9, 'subclass length');
Object.setPrototypeOf(a, { get length() { return 'own prototype'; } });
same(a.length, 'own prototype', 'replaced prototype');
same(new DataView(new ArrayBuffer(4)).length, undefined, 'DataView has no length');
