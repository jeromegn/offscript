// Int32Array element read/write loop with integer arithmetic.
const ITERATIONS = 40; // work
function run(a, b, n) {
  for (let k = 0; k < n; k++) {
    for (let i = 0; i < a.length; i++) {
      a[i] = (a[i] + b[i] * 3) | 0;
    }
  }
}
function main() {
  const N = 4096;
  const a = new Int32Array(N);
  const b = new Int32Array(N);
  for (let i = 0; i < N; i++) b[i] = i - 2048;
  run(a, b, ITERATIONS);
  let sum = 0;
  for (let i = 0; i < N; i++) sum = (sum + a[i]) | 0;
  print(sum);
}
main();
