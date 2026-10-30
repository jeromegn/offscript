// Uint8Array element read/write loop with byte arithmetic.
const ITERATIONS = 40; // work
function run(a, b, n) {
  for (let k = 0; k < n; k++) {
    for (let i = 0; i < a.length; i++) {
      a[i] = (a[i] + b[i]) & 255;
    }
  }
}
function main() {
  const N = 4096;
  const a = new Uint8Array(N);
  const b = new Uint8Array(N);
  for (let i = 0; i < N; i++) b[i] = i * 7;
  run(a, b, ITERATIONS);
  let sum = 0;
  for (let i = 0; i < N; i++) sum += a[i];
  print(sum);
}
main();
