// Float64Array element read/write loop: a[i] = a[i] * 0.5 + b[i].
const ITERATIONS = 40; // work
function run(a, b, n) {
  for (let k = 0; k < n; k++) {
    for (let i = 0; i < a.length; i++) {
      a[i] = a[i] * 0.5 + b[i];
    }
  }
}
function main() {
  const N = 4096;
  const a = new Float64Array(N);
  const b = new Float64Array(N);
  for (let i = 0; i < N; i++) b[i] = i * 0.25;
  run(a, b, ITERATIONS);
  let sum = 0;
  for (let i = 0; i < N; i++) sum += a[i];
  print(sum);
}
main();
