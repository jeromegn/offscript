// Gather/scatter through an Int32Array index table: the keys come from
// element reads, so they are boxed Numbers at run time.
const ITERATIONS = 40; // work
function gather(out, src, idx) {
  for (let i = 0; i < idx.length; i++) {
    out[i] = src[idx[i]];
  }
}
function main() {
  const N = 4096;
  const src = new Float64Array(N);
  const out = new Float64Array(N);
  const idx = new Int32Array(N);
  for (let i = 0; i < N; i++) { src[i] = i * 1.5; idx[i] = (i * 2654435761) % N; }
  for (let k = 0; k < ITERATIONS; k++) gather(out, src, idx);
  let sum = 0;
  for (let i = 0; i < N; i++) sum += out[i];
  print(sum);
}
main();
