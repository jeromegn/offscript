// Calls in cold blocks (allocation slow paths, error paths, inline-cache
// misses) keep the caller's registers: Cranelift saves the live ones around
// the call instead of keeping them in callee-saved registers or spilling them
// on the hot path (cranelift/codegen `CallInfo::cold_saves` in the Wasmtime fork). Integers,
// doubles and objects stay live across collections, rare throws and misses.

function churn(n) {
  let a = 1, b = 2.5, c = 3, d = 0.125, list = null, caught = 0;
  for (let i = 0; i < n; i++) {
    // Allocates on every iteration: its slow path collects.
    list = { v: i, f: i * 0.5, next: list };
    a = (a * 31 + i) | 0;
    b = b * 1.0000001 + d;
    c ^= i;
    d += 1e-9;
    if (i % 1009 === 1008) {
      try {
        throw new RangeError("rare " + (a & 255));
      } catch (error) {
        caught += error.message.length;
      }
    }
  }
  let total = 0;
  for (let p = list; p; p = p.next) total += p.v + p.f;
  return [a, b.toFixed(6), c, d.toFixed(9), caught, total];
}

print(churn(60000).join(","));

// Property reads whose shapes change keep missing their caches.
function readAll(objects, rounds) {
  let sum = 0, product = 1.5, count = 0;
  for (let r = 0; r < rounds; r++) {
    for (let k = 0; k < objects.length; k++) {
      const o = objects[k];
      sum += o.x + (o.y || 0);
      product = product * 0.999999 + o.x * 1e-6;
      count++;
    }
  }
  return [sum, product.toFixed(6), count];
}

const shapes = [];
for (let i = 0; i < 64; i++) {
  const o = {};
  if (i & 1) o.y = i;
  if (i & 2) o.z = -i;
  o.x = i;
  if (i & 4) o["k" + (i % 7)] = i;
  shapes.push(o);
}
print(readAll(shapes, 2000).join(","));

// An exception thrown from a rarely taken path deep in a call chain unwinds
// through frames whose live values sit in caller-saved registers.
function inner(i, scale) {
  if (i % 4093 === 4092) throw new TypeError("inner " + i);
  return i * scale;
}
function middle(n) {
  let acc = 0, x = 7, y = 0.5;
  for (let i = 0; i < n; i++) {
    acc += inner(i, y);
    x = (x * 13 + i) % 1000003;
    y += 1e-7;
  }
  return acc + x;
}
let unwound = 0;
for (let round = 0; round < 5; round++) {
  try {
    middle(10000 + round);
  } catch (error) {
    unwound += error.message.length;
  }
}
print(unwound);
