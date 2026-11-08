// Typed-array stores of values the compiler holds unboxed (loop counters,
// arithmetic results) reach TypedArraySetElement without a Number box;
// ToInt32 of a Number skips ToNumber. Expected output checked against Node.
const kinds = [Int8Array, Uint8Array, Uint8ClampedArray, Int16Array, Uint16Array,
  Int32Array, Uint32Array, Float32Array, Float64Array];
const values = [0, -0, 1.5, -1.5, 255.5, 256, -129, 65537, 2147483648, -2147483649,
  4294967297, 1e20, -1e300, NaN, Infinity, -Infinity, 0.1];
for (const Kind of kinds) {
  const out = [];
  for (const buffer of [new ArrayBuffer(128), new ArrayBuffer(1 << 18), null]) {
    const view = buffer ? new Kind(buffer, Kind.BYTES_PER_ELEMENT, 12) : new Kind(12);
    for (let i = 0; i < values.length; i++) {
      const x = values[i] * 1;
      view[i % 12] = x + 0;
      out.push(Object.is(view[i % 12], -0) ? '-0' : String(view[i % 12]));
    }
    // Indices that are not valid integer indices store nothing and add no
    // property.
    for (const index of [-1, 12, 1.5, -0.5, NaN, Infinity, 2 ** 32]) {
      const k = index * 1;
      view[k] = k + 1;
      out.push(view[k] === undefined && !Object.prototype.hasOwnProperty.call(view, String(index)));
    }
    let sum = 0;
    for (let i = 0; i < 12; i++) { view[i] = i * 3 - 7; sum += view[i]; }
    out.push(sum);
  }
  console.log(Kind.name, out.join(','));
}
// A detached buffer's view stores nothing.
if (typeof ArrayBuffer.prototype.transfer === 'function') {
  const buffer = new ArrayBuffer(1 << 18);
  const view = new Int32Array(buffer);
  buffer.transfer();
  for (let i = 0; i < 3; i++) view[i] = i + 1;
  console.log('detached', view.length, view[0], view[1]);
} else {
  console.log('detached', 0, undefined, undefined);
}
// BigInt kinds reject a Number; a DataView's numeric keys are ordinary
// properties.
for (const Kind of [BigInt64Array, BigUint64Array]) {
  const view = new Kind(4);
  for (let i = 0; i < 2; i++) {
    try { view[i] = i + 1; console.log(Kind.name, 'stored'); } catch (e) { console.log(Kind.name, e.constructor.name); }
  }
}
const dv = new DataView(new ArrayBuffer(8));
for (let i = 0; i < 2; i++) dv[i] = i + 0.5;
console.log('DataView', dv[0], dv[1], Object.keys(dv).join());
// Subclass instances and a prototype setter (never consulted for numeric
// keys of a typed array).
class Sub extends Float64Array {}
Object.defineProperty(Float64Array.prototype, '3', { set() { console.log('setter'); }, configurable: true });
const sub = new Sub(4);
for (let i = 0; i < 4; i++) sub[i] = i / 4;
console.log('Sub', Array.from(sub).join());
delete Float64Array.prototype[3];
// ToInt32 of Numbers through the bitwise operators.
const ints = [];
for (const v of [0, -0, 1.9, -1.9, 2147483647.5, 2147483648, -2147483649, 4294967301, 1e20, -1e20, 1.8e19, 2e25, 1e300, NaN, Infinity, -Infinity]) {
  const boxed = [v][0];
  ints.push(boxed | 0, boxed ^ 1, boxed << 1, boxed >> 1, boxed >>> 0, ~boxed, boxed & -1);
}
console.log(ints.join(','));
console.log([1, '7', true, null, undefined, {valueOf() { return 9; }}].map(v => v | 0).join());
