function total(values: Float64Array, factor: number): number {
  let result = 0;
  for (let i = 0; i < values.length; i++) result += values[i]! * factor;
  return result;
}
const values = new Float64Array(1024);
for (let i = 0; i < values.length; i++) values[i] = i / 8;
let check = 0;
for (let i = 0; i < 500; i++) check += total(values, (i & 3) + 1);
const start = Date.now();
for (let i = 0; i < 30000; i++) check += total(values, (i & 3) + 1);
console.log(Date.now() - start, check);
