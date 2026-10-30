// Five-point stencil over a Float64Array grid with computed offsets.
// `w` is a parameter, so `at + w` is not statically a Number.
const ITERATIONS = 8; // work
function stencil(out, x, w, h) {
  for (let j = 1; j < h - 1; j++) {
    for (let i = 1; i < w - 1; i++) {
      const at = j * w + i;
      out[at] = (x[at - 1] + x[at + 1] + x[at - w] + x[at + w]) * 0.25;
    }
  }
}
function main() {
  const W = 128;
  const H = 128;
  let x = new Float64Array(W * H);
  let y = new Float64Array(W * H);
  for (let i = 0; i < W * H; i++) x[i] = (i % 17) * 0.5;
  for (let k = 0; k < ITERATIONS; k++) {
    stencil(y, x, W, H);
    const t = x; x = y; y = t;
  }
  let sum = 0;
  for (let i = 0; i < W * H; i++) sum += x[i];
  print(sum);
}
main();
