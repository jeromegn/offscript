// Element counts must floor partial bytes and recover when a buffer regrows.
var lengthGetter = Object.getOwnPropertyDescriptor(
    Object.getPrototypeOf(Uint8Array.prototype), 'length').get;
function length(view, expected, label) {
    var actual = lengthGetter.call(view);
    if (actual !== expected) throw new Error(label + ': ' + actual + ' !== ' + expected);
}
var kinds = [Int8Array, Uint8Array, Uint8ClampedArray, Int16Array, Uint16Array,
    Int32Array, Uint32Array, Float32Array, Float64Array, BigInt64Array, BigUint64Array];
if (typeof Float16Array === 'function') kinds.push(Float16Array);
for (var Kind of kinds) {
    var width = Kind.BYTES_PER_ELEMENT;
    var buffer = new ArrayBuffer(16 * width);
    length(new Kind(buffer, 2 * width, 4), 4, 'fixed ' + Kind.name);
    length(new Kind(buffer, 2 * width), 14, 'remaining ' + Kind.name);
    var fixedBufferView = new Kind(buffer, 2 * width, 4);
    if (typeof buffer.transfer === 'function') {
        buffer.transfer();
        length(fixedBufferView, 0, 'fixed buffer detached ' + Kind.name);
    }
    var largeBuffer = new ArrayBuffer(1 << 19);
    var linearView = new Kind(largeBuffer, 2 * width, 4);
    length(linearView, 4, 'small view of large buffer ' + Kind.name);
    if (typeof largeBuffer.transfer === 'function') {
        largeBuffer.transfer();
        length(linearView, 0, 'large buffer detached ' + Kind.name);
    }
    if (typeof buffer.resize === 'function') {
        buffer = new ArrayBuffer(16 * width, {maxByteLength: 32 * width});
        var fixed = new Kind(buffer, 2 * width, 4), tracking = new Kind(buffer, 2 * width);
        for (var size of [16 * width, 6 * width - 1, 2 * width, width, 8 * width,
            0, 10 * width - 1, 32 * width]) {
            buffer.resize(size);
            length(fixed, size >= 6 * width ? 4 : 0, 'fixed resize ' + Kind.name);
            length(tracking, Math.max(0, Math.floor((size - 2 * width) / width)),
                'tracking resize ' + Kind.name);
        }
        if (typeof buffer.transfer === 'function') {
            buffer.transfer();
            length(fixed, 0, 'fixed detached ' + Kind.name);
            length(tracking, 0, 'tracking detached ' + Kind.name);
        }
    }
    if (typeof SharedArrayBuffer === 'function') {
        var shared = new SharedArrayBuffer(16 * width, {maxByteLength: 32 * width});
        var fixedShared = new Kind(shared, 2 * width, 4), trackingShared = new Kind(shared, 2 * width);
        length(fixedShared, 4, 'shared fixed ' + Kind.name);
        length(trackingShared, 14, 'shared tracking ' + Kind.name);
        if (typeof shared.grow === 'function') {
            shared.grow(20 * width + width - 1);
            length(fixedShared, 4, 'shared fixed grown ' + Kind.name);
            length(trackingShared, 18, 'shared tracking grown ' + Kind.name);
        }
    }
}
for (var wrong of [[], {}, new DataView(new ArrayBuffer(8))]) {
    var threw = false;
    try { lengthGetter.call(wrong); } catch (e) { threw = e instanceof TypeError; }
    if (!threw) throw new Error('typed length getter accepts a non-typed receiver');
}
print('typed lengths ok');
