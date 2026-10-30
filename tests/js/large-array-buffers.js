// Buffers of 256 KiB and more keep their data in linear memory (docs/memory.md).
// Every operation must behave as for a small buffer.
function check(condition, message) { if (!condition) throw new Error('large buffers: ' + message); }
var MiB = 1024 * 1024;
var buffer = new ArrayBuffer(2 * MiB + 3);
check(buffer.byteLength === 2 * MiB + 3, 'byteLength');
var u8 = new Uint8Array(buffer), i8 = new Int8Array(buffer), u16 = new Uint16Array(buffer, 0, MiB);
var i32 = new Int32Array(buffer, 8, 1000), f64 = new Float64Array(buffer, 16, 100), f32 = new Float32Array(buffer, 4096, 10);
check(u8.length === 2 * MiB + 3 && u8[0] === 0 && u8[2 * MiB + 2] === 0 && u8[2 * MiB + 3] === undefined, 'zero and bounds');
u8[1] = 255; check(i8[1] === -1 && u16[0] === 0xff00, 'aliasing bytes');
i32[0] = -2; check(u8[8] === 254 && u8[11] === 255 && i32[0] === -2, 'int32 little-endian');
f64[0] = Math.PI; check(f64[0] === Math.PI, 'float64');
f32[1] = 1.5; check(f32[1] === 1.5, 'float32');
u8[2 * MiB + 2] = 7; check(u8[2 * MiB + 2] === 7, 'last byte');
u8[2 * MiB + 3] = 9; check(u8[2 * MiB + 3] === undefined, 'write out of range ignored');
var big = new BigInt64Array(buffer, 32, 4); big[0] = -5n; check(big[0] === -5n && new BigUint64Array(buffer, 32, 1)[0] === 2n ** 64n - 5n, 'bigint');
var f16 = typeof Float16Array === 'function' ? new Float16Array(buffer, 64, 4) : null;
if (f16) { f16[0] = 1.5; check(f16[0] === 1.5, 'float16'); }
var view = new DataView(buffer);
view.setUint32(100, 0x01020304); check(u8[100] === 1 && u8[103] === 4 && view.getUint32(100) === 0x01020304, 'dataview big-endian');
view.setUint32(200, 0x01020304, true); check(u8[200] === 4 && view.getInt32(200, true) === 0x01020304, 'dataview little-endian');
view.setFloat64(2 * MiB - 8, -0.25); check(view.getFloat64(2 * MiB - 8) === -0.25, 'dataview float64');
view.setInt8(2 * MiB + 2, -3); check(view.getInt8(2 * MiB + 2) === -3 && u8[2 * MiB + 2] === 253, 'dataview int8');
view.setBigInt64(300, -7n, true); check(view.getBigInt64(300, true) === -7n, 'dataview bigint');
var threw = false; try { view.getUint32(2 * MiB + 1); } catch (e) { threw = e instanceof RangeError; } check(threw, 'dataview range');
// set, subarray, overlap
for (var i = 0; i < 16; i++) u8[1000 + i] = i;
u8.set(u8.subarray(1000, 1016), 1004); check(u8[1004] === 0 && u8[1019] === 15, 'overlapping set');
u8.set([9, 8, 7], 5000); check(u8[5000] === 9 && u8[5002] === 7, 'set from array');
var small = new Uint8Array([1, 2, 3]); u8.set(small, 6000); check(u8[6001] === 2, 'set from small typed array');
var other = new Uint8Array(MiB); other.set(u8.subarray(1000, 1020)); check(other[4] === 0 && other[19] === 15, 'set across large buffers');
new Uint16Array(buffer, 0, 1000).set(new Uint8Array([1, 2]), 10); check(u16[10] === 1 && u16[11] === 2, 'set converting');
var sub = u8.subarray(1004, 1008); check(sub.length === 4 && sub[3] === 3 && sub.buffer === buffer, 'subarray');
// slice, fill, copyWithin
var copy = buffer.slice(1000, 1020); check(copy.byteLength === 20 && new Uint8Array(copy)[19] === 15, 'ArrayBuffer slice');
var bigCopy = buffer.slice(0, 2 * MiB); check(bigCopy.byteLength === 2 * MiB && new Uint8Array(bigCopy)[1] === 255, 'large ArrayBuffer slice');
new Uint8Array(bigCopy)[1] = 1; check(u8[1] === 255, 'slice is a copy');
var typedSlice = u8.slice(1004, 1010); check(typedSlice.length === 6 && typedSlice[5] === 5, 'TypedArray slice');
u8.fill(42, 10000, 10010); check(u8[10000] === 42 && u8[10009] === 42 && u8[10010] === 0, 'fill bytes');
i32.fill(-1, 100, 102); check(i32[100] === -1 && i32[101] === -1 && i32[102] === 0, 'fill int32');
u8.copyWithin(20000, 1004, 1020); check(u8[20000] === 0 && u8[20015] === 15, 'copyWithin');
u8.copyWithin(1006, 1004, 1012); check(u8[1006] === 0 && u8[1013] === 7, 'copyWithin overlap');
// search, sort, reverse, iteration
check(u8.indexOf(42) === 10000 && u8.lastIndexOf(42) === 10009 && u8.includes(253), 'search');
var sorted = new Int32Array(new ArrayBuffer(MiB)); sorted[0] = 5; sorted[1] = -3; sorted.sort(); check(sorted[0] === -3 && sorted[sorted.length - 1] === 5, 'sort');
var reversed = new Uint8Array(MiB); reversed[0] = 1; reversed.reverse(); check(reversed[MiB - 1] === 1 && reversed[0] === 0, 'reverse');
var sum = 0; for (var value of u8.subarray(1004, 1020)) sum += value; check(sum === 104, 'iteration');
check(Array.from(u8.subarray(1004, 1008)).join() === '0,1,0,1', 'Array.from');
// typed array constructors allocate large buffers too
var made = new Float64Array(MiB / 4); made[MiB / 4 - 1] = 2.5; check(made.buffer.byteLength === 2 * MiB && made[MiB / 4 - 1] === 2.5, 'constructor allocation');
var cloned = new Float64Array(made); check(cloned[MiB / 4 - 1] === 2.5 && cloned.buffer !== made.buffer, 'copy constructor');
var converted = new Uint8Array(made.subarray(MiB / 4 - 2)); check(converted[1] === 2, 'converting constructor');
// base64 and hex take the byte path
if (typeof Uint8Array.prototype.toHex === 'function') {
  var hexed = new Uint8Array(MiB); hexed[0] = 0xab; hexed[MiB - 1] = 0xcd;
  var hex = hexed.toHex(); check(hex.length === 2 * MiB && hex.slice(0, 2) === 'ab' && hex.slice(-2) === 'cd', 'toHex');
  hexed[1] = 7; check(hexed[1] === 7 && hexed[0] === 0xab, 'writes after the byte path');
}
// transfer and detach
var moving = new ArrayBuffer(MiB); new Uint8Array(moving)[5] = 6;
var moved = moving.transfer(); check(moving.detached && moving.byteLength === 0 && new Uint8Array(moved)[5] === 6, 'transfer');
var grown = moved.transfer(3 * MiB); check(grown.byteLength === 3 * MiB && new Uint8Array(grown)[5] === 6 && new Uint8Array(grown)[3 * MiB - 1] === 0, 'transfer larger');
var shrunk = grown.transfer(10); check(shrunk.byteLength === 10 && new Uint8Array(shrunk)[5] === 6, 'transfer smaller');
var fixed = new ArrayBuffer(MiB, { maxByteLength: 2 * MiB });
fixed.resize(2 * MiB); check(fixed.byteLength === 2 * MiB, 'resizable buffers still resize');
var detachedThrew = false; try { new Uint8Array(moved); } catch (e) { detachedThrew = e instanceof TypeError; } check(detachedThrew, 'view of a detached buffer');
var early = new Uint8Array(new ArrayBuffer(MiB)); var gone = early.buffer.transfer(); check(early.length === 0 && early[0] === undefined && new Uint8Array(gone).length === MiB, 'detached view');
// Dead buffers return their pages: far more than memory can hold, one at a time.
for (var round = 0; round < 64; round++) {
  var temporary = new Uint8Array(64 * MiB);
  temporary[round] = round; check(temporary[round] === round && temporary[round + 1] === 0, 'reused pages are zero');
}
// Runs freed after every page was written, merged with their neighbours and
// split again, read as zero wherever they are reused (the host may discard
// them, or the runtime zeroes them).
for (var round = 0; round < 6; round++) {
  var sizes = [3 * MiB, MiB + 4096, 5 * MiB];
  var held = sizes.map(function (size) {
    var bytes = new Uint8Array(size);
    for (var at = 0; at < size; at += 4096) bytes[at] = 0xff;
    bytes[size - 1] = 0xff;
    return bytes;
  });
  held = null;
  JAWSM.collectGarbage();
  var again = new Uint8Array(7 * MiB);
  var clean = true;
  for (var at = 0; at < again.length; at += 4096) if (again[at] !== 0) clean = false;
  check(clean && again[again.length - 1] === 0, 'written runs are zero when reused');
  again.fill(0xee);
}
print('ok');
