// Build a new tree for each capacity. The high and low surrogates occur
// in different leaves, with a UTF-16 slice and a Latin-1 literal nearby.
const encoder = new TextEncoder();
const decoder = new TextDecoder();
const a = 'a'.repeat(80), b = 'b'.repeat(80);
function pair(left, right) { return left + right; }
function input() {
  const left = pair(a, 'é中');
  const right = pair(b + '\ud83d', '\udc2c');
  return pair(left, right);
}
const expected = a + 'é中' + b + '🐬';
for (const capacity of [0, 79, 80, 81, 82, 84, 85, 163, 164, 165, 166, 167, 168, 169, 175]) {
  const buf = new Uint8Array(200).fill(41);
  const view = buf.subarray(3, capacity + 3);
  const r = encoder.encodeInto(input(), view);
  const read = capacity < 80 ? capacity : capacity < 82 ? 80 : capacity < 85 ? 81 :
    capacity < 165 ? capacity - 3 : capacity < 169 ? 162 : 164;
  const written = read < 81 ? read : read === 81 ? 82 : read < 164 ? read + 3 : 169;
  if (r.read !== read || r.written !== written) throw Error('count ' + capacity);
  if (decoder.decode(view.subarray(0, written)) !== expected.slice(0, read))
    throw Error('content ' + capacity);
  if (buf[2] !== 41 || buf[3 + written] !== 41) throw Error('overflow');
}
const full = encoder.encode(input());
if (full.buffer.byteLength !== 169 || decoder.decode(full) !== expected) throw Error('length');
const tail = ('%%雪' + b + '&&').slice(2, -2);
const broken = pair(a + '\ud800', pair(tail, '\udfff'));
if (decoder.decode(encoder.encode(broken)) !== a + '�雪' + b + '�') throw Error('replacement');
if (decoder.decode(full) !== expected) throw Error('scratch alias');
