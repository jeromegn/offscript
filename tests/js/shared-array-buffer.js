function check(c, m) { if (!c) throw new Error(m); }
function same(a, b, m) { if (!Object.is(a, b)) throw new Error(m + ': ' + a + ' !== ' + b); }
var sab = new SharedArrayBuffer(64);
var u8 = new Uint8Array(sab);
var i32 = new Int32Array(sab, 8, 4);
var f64 = new Float64Array(sab, 32);
var b64 = new BigInt64Array(sab, 48, 2);
same(u8.length, 64, 'u8 length'); same(i32.length, 4, 'i32 length'); same(f64.length, 4, 'f64 length');
same(i32.byteOffset, 8, 'byteOffset'); same(i32.byteLength, 16, 'byteLength'); check(i32.buffer === sab, 'buffer identity');
i32[0] = -5; same(i32[0], -5, 'i32 store'); same(u8[8], 251, 'aliased byte');
u8[9] = 1; same(i32[0], -65029, 'alias');
f64[1] = 1.5; same(f64[1], 1.5, 'f64'); f64[2] = -0; same(f64[2], -0, '-0');
b64[0] = -1n; same(b64[0], -1n, 'bigint'); same(new BigUint64Array(sab, 48, 1)[0], 18446744073709551615n, 'biguint');
same(i32[10], undefined, 'oob read'); i32[10] = 3; same(i32[10], undefined, 'oob write');
check(0 in i32 && !(4 in i32), 'has'); same(Object.keys(i32).join(), '0,1,2,3', 'keys');
var small = new Int16Array(new SharedArrayBuffer(8));
small.fill(7); same(small.join(), '7,7,7,7', 'fill');
small.set([1, 2], 1); same(small.join(), '7,1,2,7', 'set array');
small.set(new Int16Array([9, 8]), 2); same(small.join(), '7,1,9,8', 'set typed');
var plain = new Int16Array(4); plain.set(small); same(plain.join(), '7,1,9,8', 'set from shared');
small.set(new Uint8Array([250]), 0); same(small[0], 250, 'set convert');
same(small.indexOf(9), 2, 'indexOf'); check(small.includes(8), 'includes'); same(small.lastIndexOf(7), -1, 'lastIndexOf');
same(small.map(function (x) { return x * 2; }).join(), '500,2,18,16', 'map');
same(small.filter(function (x) { return x < 10; }).join(), '1,9,8', 'filter');
same(small.reduce(function (a, x) { return a + x; }, 0), 268, 'reduce');
same(small.slice(1, 3).join(), '1,9', 'slice'); check(!(small.slice(1).buffer instanceof SharedArrayBuffer), 'slice buffer');
var sub = small.subarray(1, 3); check(sub.buffer === small.buffer, 'subarray shares'); sub[0] = 42; same(small[1], 42, 'subarray alias');
small.reverse(); same(small.join(), '8,9,42,250', 'reverse');
same(small.toReversed().join(), '250,42,9,8', 'toReversed');
same(small.with(0, 1).join(), '1,9,42,250', 'with');
same(small.toSorted().join(), '8,9,42,250', 'toSorted');
small.sort(function (a, b) { return b - a; }); same(small.join(), '250,42,9,8', 'sort');
small.copyWithin(0, 2); same(small.join(), '9,8,9,8', 'copyWithin');
var seen = []; for (var v of small) seen.push(v); same(seen.join(), '9,8,9,8', 'iterate');
same(Array.from(small.entries()).join(';'), '0,9;1,8;2,9;3,8', 'entries');
same(new Int16Array(small).join(), '9,8,9,8', 'copy construct'); same(new Float32Array(small).join(), '9,8,9,8', 'convert construct');
same(small.at(-1), 8, 'at'); check(small.every(function (x) { return x > 7; }), 'every');
var dv = new DataView(sab, 4, 16);
dv.setInt32(0, -2, true); same(dv.getInt32(0, true), -2, 'dv le'); same(dv.getUint8(0), 254, 'dv byte');
dv.setFloat64(8, Math.PI); same(dv.getFloat64(8), Math.PI, 'dv be'); same(dv.byteLength, 16, 'dv length'); same(dv.byteOffset, 4, 'dv offset');
dv.setBigInt64(0, -3n, false); same(dv.getBigInt64(0, false), -3n, 'dv bigint');
var threw = false; try { dv.getInt32(14); } catch (e) { threw = e instanceof RangeError; } check(threw, 'dv range');
var g = new SharedArrayBuffer(4, { maxByteLength: 16 }); var tracking = new Uint8Array(g); var fixed = new Uint8Array(g, 0, 4);
same(tracking.length, 4, 'tracking'); g.grow(12); same(tracking.length, 12, 'tracking grows'); same(fixed.length, 4, 'fixed stays');
Object.preventExtensions(fixed); var refused = false; try { Object.preventExtensions(tracking); } catch (e) { refused = true; } check(refused, 'tracking preventExtensions');
// SharedArrayBuffer itself (docs/atomics.md).
function throwsType(f, m) { try { f(); } catch (e) { if (e instanceof TypeError) return; throw e; } throw new Error(m); }
function throwsRange(f, m) { try { f(); } catch (e) { if (e instanceof RangeError) return; throw e; } throw new Error(m); }
var fixedBuffer = new SharedArrayBuffer(16);
same([fixedBuffer.byteLength, fixedBuffer.growable, fixedBuffer.maxByteLength].join(), '16,false,16', 'fixed buffer');
same(Object.prototype.toString.call(fixedBuffer), '[object SharedArrayBuffer]', 'tag');
var growable = new SharedArrayBuffer(4, { maxByteLength: 64 });
same([growable.byteLength, growable.growable, growable.maxByteLength].join(), '4,true,64', 'growable buffer');
growable.grow(32); same(growable.byteLength, 32, 'grow');
throwsRange(function () { growable.grow(8); }, 'shrink');
throwsRange(function () { growable.grow(65); }, 'beyond maximum');
throwsType(function () { fixedBuffer.grow(32); }, 'fixed grow');
throwsRange(function () { new SharedArrayBuffer(10, { maxByteLength: 5 }); }, 'length above maximum');
throwsType(function () { Object.getOwnPropertyDescriptor(ArrayBuffer.prototype, 'byteLength').get.call(fixedBuffer); }, 'ArrayBuffer getter');
throwsType(function () { ArrayBuffer.prototype.slice.call(fixedBuffer); }, 'ArrayBuffer slice');
throwsType(function () { Object.getOwnPropertyDescriptor(SharedArrayBuffer.prototype, 'byteLength').get.call(new ArrayBuffer(1)); }, 'shared getter');
new Uint8Array(fixedBuffer).set([1, 2, 3, 4, 5, 6], 2);
var sliced = fixedBuffer.slice(4, 12);
check(sliced instanceof SharedArrayBuffer && sliced !== fixedBuffer && sliced.byteLength === 8, 'slice');
same(new Uint8Array(sliced).join(), '3,4,5,6,0,0,0,0', 'slice copies');
check(SharedArrayBuffer[Symbol.species] === SharedArrayBuffer, 'species');
// Buffers the program drops return their blocks: the loop allocates more
// than the shared memory can hold at once.
for (var n = 0; n < 6000; n++) new SharedArrayBuffer(1 << 20);
print('shared array buffers ok');
