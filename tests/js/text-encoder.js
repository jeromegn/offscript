'use strict';
function check(value, message) { if (!value) throw new Error(message); }
function fails(f) { try { f(); return 'none'; } catch (e) { return e.name; } }
const encoder = new TextEncoder();
console.log('metadata', TextEncoder.name, TextEncoder.length, encoder.encoding,
  encoder instanceof TextEncoder, Object.prototype.toString.call(encoder));
for (const name of ['encoding', 'encode', 'encodeInto']) {
  const d = Object.getOwnPropertyDescriptor(TextEncoder.prototype, name);
  const f = d.get || d.value;
  console.log(name, f.name, f.length, d.enumerable, d.configurable, d.writable);
}
const globalDescriptor = Object.getOwnPropertyDescriptor(globalThis, 'TextEncoder');
console.log('global', globalDescriptor.writable, globalDescriptor.enumerable, globalDescriptor.configurable);
console.log('prototype', Object.getPrototypeOf(TextEncoder) === Function.prototype,
  Object.getPrototypeOf(TextEncoder.prototype) === Object.prototype,
  Object.getOwnPropertyDescriptor(TextEncoder, 'prototype').writable);
console.log('tag', JSON.stringify(Object.getOwnPropertyDescriptor(TextEncoder.prototype, Symbol.toStringTag)));
console.log('errors', fails(() => TextEncoder()), fails(() => encoder.encode(Symbol())),
  fails(() => encoder.encode.call({})), fails(() => encoder.encodeInto('a', new Int8Array(3))),
  fails(() => encoder.encodeInto('a', new Uint8ClampedArray(3))), fails(() => encoder.encodeInto(3, new Uint8Array(3))));
for (const value of [undefined, null, false, 123, {toString() { return 'é'; }}]) {
  console.log('coerce', Array.from(encoder.encode(value)).join(','));
}
const mixed = 'Aé中😀\ud800B\udc00';
for (const text of ['', 'ASCII', 'éÿ', '中😀', '\ud800', '\udc00', '\ud800\ud800\udc00', mixed,
  'xx' + mixed, ('--' + mixed + '--').slice(2, -2), String.fromCharCode(65, 233, 20013, 55357, 56832)]) {
  const bytes = encoder.encode(text);
  console.log('encode', bytes.length, Array.from(bytes).join(','));
}
const expected = encoder.encode(mixed);
for (let size = 0; size <= expected.length + 1; size++) {
  const backing = new Uint8Array(size + 4); backing.fill(99);
  const destination = backing.subarray(2, size + 2);
  const result = encoder.encodeInto(mixed, destination);
  check(result.written <= size, 'capacity');
  check(backing[0] === 99 && backing[1] === 99 && backing[size+2] === 99, 'offset');
  check(Object.keys(result).join(',') === 'read,written', 'result order');
  check(Array.from(destination.subarray(0,result.written)).join(',') === Array.from(expected.subarray(0,result.written)).join(','), 'prefix');
  console.log('into', size, JSON.stringify(result), Array.from(destination).join(','));
}
for (const text of ['a'.repeat(1048576), 'é中😀'.repeat(65536)]) {
  const bytes = encoder.encode(text);
  const target = new Uint8Array(bytes.length);
  const result = encoder.encodeInto(text, target);
  check(result.read === text.length && result.written === bytes.length, 'large counts');
  check(target[0] === bytes[0] && target[target.length-1] === bytes[bytes.length-1], 'large data');
  console.log('large', text.length, bytes.length, result.read, result.written);
}
const detached = new Uint8Array(4); detached.buffer.transfer();
console.log('detached', JSON.stringify(encoder.encodeInto('a', detached)));
class DerivedEncoder extends TextEncoder {}
console.log('subclass', new DerivedEncoder() instanceof DerivedEncoder, new DerivedEncoder().encode('a')[0]);
const savedEncoder = TextEncoder;
globalThis.TextEncoder = 42; console.log('replace', TextEncoder); globalThis.TextEncoder = savedEncoder;
console.log('encoder ok');
const EncoderBound=TextEncoder.bind(null);
const encoderBound=new EncoderBound();
console.log('bound encoder',encoderBound instanceof TextEncoder,encoderBound.encode('A')[0]);
function NullEncoderTarget(){};NullEncoderTarget.prototype=null;
const nullEncoder=Reflect.construct(TextEncoder,[],NullEncoderTarget);
console.log('null prototype encoder',Object.getPrototypeOf(nullEncoder)===Object.prototype,TextEncoder.prototype.encode.call(nullEncoder,'A')[0]);
const detachedOffsetBuffer=new ArrayBuffer(8),detachedOffset=new Uint8Array(detachedOffsetBuffer,3,2);detachedOffsetBuffer.transfer();
console.log('detached offset',JSON.stringify(encoder.encodeInto('ascii',detachedOffset)),JSON.stringify(encoder.encodeInto('',detachedOffset)));
const resizedBuffer=new ArrayBuffer(8,{maxByteLength:16}),resizedDestination=new Uint8Array(resizedBuffer,3,2);resizedBuffer.resize(1);
console.log('out of bounds',JSON.stringify(encoder.encodeInto('ascii',resizedDestination)));
const asciiSlice=(String.fromCharCode(233)+'x'.repeat(1024)).slice(1),asciiSliceDestination=new Uint8Array(1024);
console.log('ascii slice',JSON.stringify(encoder.encodeInto(asciiSlice,asciiSliceDestination)),asciiSliceDestination[0],asciiSliceDestination[1023],encoder.encode(asciiSlice).length);
