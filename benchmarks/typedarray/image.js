// Image-like RGBA pass over a Uint8ClampedArray: brightness/contrast and a
// grayscale channel, stepping four bytes per pixel.
const ITERATIONS = 8; // work
function adjust(data, contrast, brightness) {
  for (let p = 0; p < data.length; p += 4) {
    const r = data[p] * contrast + brightness;
    const g = data[p + 1] * contrast + brightness;
    const b = data[p + 2] * contrast + brightness;
    data[p] = r;
    data[p + 1] = g;
    data[p + 2] = b;
    data[p + 3] = (r * 0.299 + g * 0.587 + b * 0.114);
  }
}
function main() {
  const W = 128;
  const H = 128;
  const data = new Uint8ClampedArray(W * H * 4);
  for (let i = 0; i < data.length; i++) data[i] = (i * 31) & 255;
  for (let k = 0; k < ITERATIONS; k++) {
    adjust(data, 1.05, k & 1 ? -3 : 3);
  }
  let sum = 0;
  for (let i = 0; i < data.length; i++) sum += data[i];
  print(sum);
}
main();
