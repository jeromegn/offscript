// An ArrayBuffer below 256 KiB uses a GC array. Larger fixed buffers can
// use linear memory. Exercise both directions with distinct view offsets.
function check(ok, label) {
    if (!ok) throw Error(label);
}
const threshold = 256 * 1024;
const large = new Uint8Array(threshold + 29);
const small = new Uint8Array(threshold - 1);
for (let i = 0; i < small.length; ++i) small[i] = (i * 173 + 9) & 255;

for (const length of [0, 1, 7, 16, 257, small.length - 13]) {
    large.fill(42);
    large.subarray(11).set(small.subarray(3, 3 + length), 6);
    check(large[16] === 42 && large[17 + length] === 42, 'large guards');
    const back = new Uint8Array(length + 10);
    back.fill(18);
    back.subarray(2).set(large.subarray(17, 17 + length), 5);
    check(back[6] === 18 && back[7 + length] === 18, 'small guards');
    for (let i = 0; i < length; ++i) {
        if (large[17 + i] !== small[3 + i] || back[7 + i] !== small[3 + i]) throw Error('round trip');
    }
}

// A like-typed copy must preserve NaN payloads and signed zero bit for bit.
const words = new ArrayBuffer(40);
new Uint32Array(words).set([0, 0, 0x76543210, 0x7ff80000, 0, 0x80000000]);
new Float64Array(large.buffer, 8, 4).set(new Float64Array(words, 8, 2), 1);
const result = new ArrayBuffer(32);
new Float64Array(result, 8).set(new Float64Array(large.buffer, 16, 2));
const bits = new Uint32Array(result);
check(bits[2] === 0x76543210 && bits[3] === 0x7ff80000 && bits[4] === 0 && bits[5] === 0x80000000, 'float bits');

// ArrayBuffer operations use the raw byte path, including non-word lengths.
const sliced = large.buffer.slice(15, 33);
const before = new Uint8Array(sliced)[1];
large[16] ^= 255;
check(new Uint8Array(sliced)[1] === before, 'independent slice');
const grown = sliced.transfer(threshold);
check(sliced.detached && new Uint8Array(grown)[1] === before && new Uint8Array(grown)[18] === 0, 'grow');
const shrunk = grown.transfer(17);
check(grown.detached && new Uint8Array(shrunk)[1] === before, 'shrink');

// Overlapping writes keep memmove semantics at either size.
for (const view of [small, large]) {
    view.set([1, 2, 3, 4]);
    view.set(view.subarray(0, 3), 1);
    check(view[0] === 1 && view[1] === 1 && view[2] === 2 && view[3] === 3, 'overlap');
}
