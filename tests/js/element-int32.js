// Numeric element reads immediately coerced with | 0 keep general [[Get]]
// and ToNumeric behavior when the guarded numeric path does not apply.
function check(actual, expected, label) {
    if (actual !== expected) throw new Error(label + ': ' + actual + ' != ' + expected);
}
function readIndex(array, index) { return array[index] | 0; }
function readZero(array) { return array[0] | 0; }
function readNegativeZero(array) { return array[0] | -0; }
var kinds = [Int8Array, Uint8Array, Uint8ClampedArray, Int16Array,
    Uint16Array, Int32Array, Uint32Array, Float32Array, Float64Array];
if (typeof Float16Array === 'function') kinds.push(Float16Array);
for (var k = 0; k < kinds.length; k++) {
    var a = new kinds[k](8);
    a[0] = 123; a[1] = -1; a[2] = 1.5; a[3] = NaN;
    a[4] = Infinity; a[5] = 4294967297; a[6] = -4294967297;
    for (var i = 0; i < a.length; i++) {
        var value = a[i];
        check(readIndex(a, i), value | 0, 'typed element');
    }
    check(readZero(a), 123, 'typed constant index');
    check(readNegativeZero(a), 123, 'negative zero operand');
    check(readIndex(a, -1), 0, 'negative index');
    check(readIndex(a, 8), 0, 'out of bounds');
    check(readIndex(a, 0.5), 0, 'fractional index');
    check(readIndex(a, '0'), 123, 'string key');
    var sub = a.subarray(1, 3);
    check(readZero(sub), a[1] | 0, 'offset view');
    // The large buffer uses linear storage; small buffers exercise GC arrays.
    var large = new kinds[k](262144);
    for (var i = 0; i < 7; i++) large[i + 1] = a[i];
    var offset = large.subarray(1, 8);
    for (var i = 0; i < offset.length; i++) {
        var element = offset[i];
        check(readIndex(offset, i), element | 0, 'linear offset element');
    }
    check(readIndex(offset, -1), 0, 'linear negative index');
    check(readIndex(offset, 7), 0, 'linear out of bounds');
    check(readIndex(offset, 0.5), 0, 'linear fractional index');
    check(readIndex(offset, -0), a[0] | 0, 'linear negative zero index');
    check(readIndex(offset, -2147483648), 0, 'linear signed minimum index');
    check(readIndex(offset, 2147483647), 0, 'linear signed maximum index');
    check(readIndex(offset, 2147483648), 0, 'linear unsigned index');
    check(readIndex(offset, 4294967296), 0, 'linear overflow index');
    check(readIndex(offset, NaN), 0, 'linear NaN index');
    check(readIndex(offset, Infinity), 0, 'linear infinite index');
}
if (typeof ArrayBuffer.prototype.transfer === 'function') {
    var detached = new Int32Array(new ArrayBuffer(262144));
    detached[0] = 19;
    detached.buffer.transfer();
    check(readZero(detached), 0, 'detached linear storage');
}
if (typeof ArrayBuffer.prototype.resize === 'function') {
    var buffer = new ArrayBuffer(16, {maxByteLength: 64});
    var fixed = new Int32Array(buffer, 4, 2);
    var tracking = new Int32Array(buffer, 4);
    fixed[0] = 37;
    check(readZero(fixed), 37, 'resizable fixed view');
    check(readZero(tracking), 37, 'length tracking view');
    buffer.resize(4);
    check(readZero(fixed), 0, 'resized fixed view out of bounds');
    check(readZero(tracking), 0, 'resized tracking view out of bounds');
    buffer.resize(16);
    tracking[0] = 29;
    check(readZero(fixed), 29, 'regrown fixed view');
}
if (typeof SharedArrayBuffer === 'function') {
    check(readZero(new Int32Array(new SharedArrayBuffer(8))), 0, 'shared fallback');
}
var dense = [123, -1, 1.5, NaN, Infinity, 4294967297, -4294967297];
for (var i = 0; i < dense.length; i++) check(readIndex(dense, i), dense[i] | 0, 'dense');
// Saturating index conversion must defer to ordinary property lookup for
// fractions, NaN, infinities and values outside the signed index range.
var unusual = [-2147483649, -2147483648, -1, -0, 0.5, 2147483647,
    2147483648, 4294967295, 4294967296, NaN, Infinity, -Infinity];
for (var i = 0; i < unusual.length; i++) {
    var key = unusual[i];
    var named = [17];
    var proto = Object.create(Array.prototype);
    if (key !== 0) Object.defineProperty(proto, String(key), {value: 29, configurable: true});
    Object.setPrototypeOf(named, proto);
    check(readIndex(named, key), key === 0 ? 17 : 29, 'unusual Array index');
}
var mixed = [123, '19', null, undefined, false, -0, NaN, Infinity];
for (var i = 0; i < mixed.length; i++) check(readIndex(mixed, i), mixed[i] | 0, 'boxed Array');
check(readIndex([], 0), 0, 'hole');
check(readZero({0: '19'}), 19, 'string value');
check(readZero({0: null}), 0, 'null value');
check(readZero({0: true}), 1, 'boolean value');
var order = '';
var value = {valueOf: function () { order += 'V'; return 31; }};
var object = {get x() { order += 'G'; return value; }};
var key = {toString: function () { order += 'K'; return 'x'; }};
check(readIndex(object, key), 31, 'converted key and getter');
check(order, 'KGV', 'conversion order and once-only read');
order = '';
var proxy = new Proxy(object, {get: function (target, name) {
    order += 'P'; return target[name];
}});
check(readIndex(proxy, 'x'), 31, 'proxy value');
check(order, 'PGV', 'proxy once');
// A comma expression can return a literal zero after observable RHS work.
// Its conversion must stay after that work, so it cannot use the fused read.
function readAfterEffect(array) { return array[0] | (order += 'R', 0); }
order = '';
var effectSource = {get 0() { order += 'G'; return value; }};
check(readAfterEffect(effectSource), 31, 'effectful right operand');
check(order, 'GRV', 'read then RHS then coercion');
function throwsTypeError(object) {
    try { readZero(object); } catch (error) { return error instanceof TypeError; }
    return false;
}
check(throwsTypeError({0: 1n}), true, 'mixed BigInt');
check(throwsTypeError(new BigInt64Array([1n])), true, 'BigInt typed array');
check(readIndex(new BigInt64Array([1n]), 1), 0, 'BigInt out of bounds');
var dataView = new DataView(new ArrayBuffer(8));
dataView[0] = 31;
check(readZero(dataView), 31, 'DataView ordinary indexed property');
check(readIndex(dataView, 1), 0, 'DataView absent indexed property');
check(throwsTypeError({0: Symbol('element')}), true, 'Symbol value');
check(throwsTypeError(null), true, 'null receiver');
order = '';
check(throwsTypeError({get 0() { order += 'G'; return {valueOf: function () {
    order += 'V'; return 1n;
}}; }}), true, 'object to BigInt');
check(order, 'GV', 'throwing conversion once');
// Dynamic units are optional in the whole-module regression runner.
var indirect = globalThis.eval;
if (typeof indirect === 'function') {
    var fromEval = indirect('(function (a, i) { return a[i] | 0; })');
    check(fromEval(new Int32Array([42]), 0), 42, 'dynamic numeric read');
    check(fromEval({0: '23'}, 0), 23, 'dynamic fallback');
}
print('element int32 ok');
