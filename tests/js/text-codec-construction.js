function assert(value, message) { if (!value) throw new Error(message); }
function outcome(label) {
  try { return new TextDecoder(label).encoding; }
  catch (error) { return error.name; }
}
const labels = ['utf-8', 'utf8', 'utf-16le', 'UTF-8', ' utf-8', 'utf-8\0',
  new String('utf-8'), String.fromCharCode(117, 116, 102, 45, 56),
  ('中utf-8中').slice(1, -1), ['ut', 'f-8'].join('')];
for (const label of labels) console.log('label', outcome(label));
let calls = 0;
const labelObject = { toString() { calls++; return 'utf-8'; } };
assert(new TextDecoder(labelObject).encoding === 'utf-8', 'coercion');
assert(calls === 1, 'exactly one ToString');
let rejectedCalls = 0;
const rejected = { toString() { rejectedCalls++; return 'utf-8\0'; } };
assert(outcome(rejected) === 'RangeError' && rejectedCalls === 1, 'rejected coercion');
const thrown = {};
try { new TextDecoder({ toString() { throw thrown; } }); throw new Error('missing throw'); }
catch (error) { assert(error === thrown, 'coercion exception'); }
class Decoder extends TextDecoder {}
class Encoder extends TextEncoder {}
for (const [Constructor, Base] of [[Decoder, TextDecoder], [Encoder, TextEncoder]]) {
  const instance = new Constructor();
  assert(Object.getPrototypeOf(instance) === Constructor.prototype, 'subclass prototype');
  assert(instance instanceof Constructor && instance instanceof Base, 'subclass brand');
  assert(instance.encoding === 'utf-8', 'subclass getter');
}
for (const Base of [TextDecoder, TextEncoder]) {
  function Target() {}
  const prototype = { custom: true };
  Target.prototype = prototype;
  const instance = Reflect.construct(Base, [], Target);
  assert(Object.getPrototypeOf(instance) === prototype, 'Reflect custom prototype');
  const getter = Object.getOwnPropertyDescriptor(Base.prototype, 'encoding').get;
  assert(getter.call(instance) === 'utf-8', 'Reflect brand');
  Target.prototype = 3;
  assert(Object.getPrototypeOf(Reflect.construct(Base, [], Target)) === Object.prototype,
    'Reflect primitive prototype');
}
const events = [];
new TextDecoder({ toString() { events.push('label'); return 'utf-8'; } }, {
  get fatal() { events.push('fatal'); return false; },
  get ignoreBOM() { events.push('ignore'); return false; }
});
assert(events.slice(0, 3).join(',') === 'label,fatal,ignore', 'options order');
const encoder = new TextEncoder();
const destination = new Uint8Array(16);
const first = encoder.encodeInto('', destination);
first.read = 12; delete first.written; Object.setPrototypeOf(first, null);
const second = encoder.encodeInto('', destination);
assert(second !== first && second.read === 0 && second.written === 0, 'fresh result');
assert(Object.getPrototypeOf(second) === Object.prototype, 'result prototype');
assert(Object.keys(second).join(',') === 'read,written', 'result order');
for (const name of ['read', 'written']) {
  const descriptor = Object.getOwnPropertyDescriptor(second, name);
  assert(descriptor.writable && descriptor.enumerable && descriptor.configurable, 'result flags');
}
let setterCalls = 0;
Object.defineProperty(Object.prototype, 'read', { configurable: true, set() { setterCalls++; } });
Object.defineProperty(Object.prototype, 'written', { configurable: true, set() { setterCalls++; } });
try {
  const result = encoder.encodeInto('', destination);
  assert(result.read === 0 && result.written === 0 && setterCalls === 0, 'own result fields');
} finally { delete Object.prototype.read; delete Object.prototype.written; }
for (const label of ['utf-8', 'utf-16le']) {
  const decoder = new TextDecoder(label);
  assert(decoder.decode() === '', 'empty default');
  assert(decoder.decode(new Uint8Array(0), { stream: true }) === '', 'empty stream');
  assert(decoder.decode() === '', 'empty flush');
}
const pending = new TextDecoder();
pending.decode(new Uint8Array([0xe2]), { stream: true });
assert(pending.decode() === '\ufffd', 'empty pending flush');
const fatal = new TextDecoder('utf-8', { fatal: true });
fatal.decode(new Uint8Array([0xe2]), { stream: true });
try { fatal.decode(); throw new Error('missing fatal'); }
catch (error) { assert(error instanceof TypeError, 'empty fatal pending flush'); }
assert(encoder.encode().length === 0 && encoder.encode('').length === 0, 'empty encode');
console.log('construction and empty boundaries pass');
