// offscript run bench/web/typedarray/mixed-copy.mjs --node-compat
// Node host results use packed GC arrays even when the destination would
// normally use linear memory. Preallocate both buffers and all views.
import { randomBytes } from 'node:crypto';
import { Buffer } from 'node:buffer';

function measure(target, source) {
  const count = Math.min(4096, Math.floor(4194304 / source.length));
  const samples = [];
  for (let round = 0; round < 8; round++) {
    const start = performance.now();
    for (let i = 0; i < count; i++) target.set(source);
    const ns = (performance.now() - start) * 1e6 / count;
    if (round) samples.push(ns);
  }
  if (!target.subarray(0, source.length).equals(source)) throw Error('copy mismatch');
  return Math.round(samples.sort((a, b) => a - b)[3]);
}

const capacity = 4194304;
const packed = randomBytes(capacity);
const linear = Buffer.alloc(capacity);
const other = Buffer.alloc(capacity);
const packedDst = randomBytes(capacity);

console.log('bytes  GC-to-linear  linear-to-GC  linear-to-linear  (ns/copy)');
for (const size of [64, 4096, 65536, 262144, capacity]) {
  const input = packed.subarray(0, size);
  const view = linear.subarray(0, size);
  console.log(size, measure(linear, input), measure(packedDst, view), measure(other, view));
}

console.log('bytes  GC-to-freshly-allocated-buffer  (ns/copy)');
for (const size of [262143, 262144]) {
  console.log(size, measure(Buffer.alloc(size), packed.subarray(0, size)));
}
