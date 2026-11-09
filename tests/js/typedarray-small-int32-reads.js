function check(actual, expected, label) {
    if (!Object.is(actual, expected)) throw new Error(label + ': ' + String(actual));
}
function intElement(a, i) { return a[+i] | 0; }
function intKey(a, i) { return a[i] | 0; }
var kinds = [Uint8Array, Int8Array, Uint8ClampedArray];
for (var k = 0; k < kinds.length; k++) {
    var buffer = new ArrayBuffer(24);
    var view = new kinds[k](buffer, 5, 8);
    view[0] = 255; view[1] = 128; view[7] = 42;
    var first = k === 1 ? -1 : 255, second = k === 1 ? -128 : 128;
    for (var n = 0; n < 4; n++) {
        check(intElement(view, -0), first, 'negative zero');
        check(intElement(view, 1), second, 'signed byte');
        check(intKey(view, 7), 42, 'last byte');
        check(intKey(view, '1'), second, 'string key');
        for (var key of [-2147483648, -1, -0.5, 0.5, 8, 2147483647,
                         2147483648, 4294967296, NaN, Infinity, -Infinity]) {
            check(intElement(view, key), 0, 'invalid number index');
            check(intKey(view, key), 0, 'invalid dynamic key');
        }
    }
    var resizable = new ArrayBuffer(24, { maxByteLength: 48 });
    var fixed = new kinds[k](resizable, 5, 8);
    var tracking = new kinds[k](resizable, 5);
    fixed[0] = 111;
    resizable.resize(10);
    check(intElement(fixed, 0), 0, 'whole fixed view out of bounds');
    check(intElement(tracking, 0), 111, 'tracking view still in bounds');
    resizable.resize(24);
    check(intElement(fixed, 0), 111, 'fixed view regrows');
    fixed[7] = 77;
    check(intElement(fixed, 7), 77, 'last regrown byte');
    resizable.resize(3);
    check(intKey(fixed, 0), 0, 'offset out of bounds');
    check(intElement(tracking, 0), 0, 'tracking offset out of bounds');
    buffer.transfer();
    check(intElement(view, 0), 0, 'detached view');
}
// Other storage kinds and Number conversions keep their general path.
for (var Kind of [Int16Array, Uint16Array, Int32Array, Uint32Array, Float32Array, Float64Array]) {
    var wide = new Kind([1, 65535, 4294967295]);
    check(intElement(wide, 0), 1, 'wide first');
    check(intElement(wide, 3), 0, 'wide out of bounds');
}
var floats = new Float64Array([NaN, Infinity, -Infinity, -0, 4294967297]);
check(intElement(floats, 0), 0, 'NaN');
check(intElement(floats, 1), 0, 'positive infinity');
check(intElement(floats, 2), 0, 'negative infinity');
check(intElement(floats, 3), 0, 'negative zero value');
check(intElement(floats, 4), 1, 'modulo int32');
var big = new BigInt64Array([1n]), threw = false;
try { intElement(big, 0); } catch (e) { threw = e instanceof TypeError; }
check(threw, true, 'BigInt rejects Number bitwise operand');
check(intElement(big, 1), 0, 'out of bounds BigInt view');
if (typeof SharedArrayBuffer === 'function') {
    var shared = new Int8Array(new SharedArrayBuffer(8)); shared[3] = -7;
    check(intElement(shared, 3), -7, 'shared byte fallback');
}
