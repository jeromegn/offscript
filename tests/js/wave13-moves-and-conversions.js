// Wave 13 regression: float-to-integer conversions whose NaN and overflow
// handling is out of line, and values that stay live across rare calls while
// more of them are in use than there are registers.

function same(actual, expected, message) {
  if (!Object.is(actual, expected)) throw new Error(`FAIL: ${message}: ${String(actual)}, not ${String(expected)}`);
}

// ---- 1. Conversions, in range and not, in one loop ----
{
  // ToInt32 by the specification's steps, on exact integers.
  function reference(x) {
    if (!Number.isFinite(x)) return 0;
    const wrapped = ((Math.trunc(x) % 4294967296) + 4294967296) % 4294967296;
    return wrapped >= 2147483648 ? wrapped - 4294967296 : wrapped + 0;
  }
  const edges = [
    0, -0, 0.5, -0.5, 0.9999999999999999, -0.9999999999999999, 1, -1, 1.5, -1.5,
    2147483646.5, 2147483647, 2147483647.5, 2147483648, 2147483649, 4294967295, 4294967295.5, 4294967296, 4294967297.25,
    -2147483647.5, -2147483648, -2147483648.5, -2147483649, -4294967295, -4294967296, -4294967297,
    9007199254740991, -9007199254740991, 9007199254740992, 9223372036854774784, 9223372036854775807, -9223372036854775808,
    -9223372036854777856, 18446744073709551616, 1e20, -1e20, 1e21, 2 ** 84 + 2 ** 33, 1e300, -1e300,
    NaN, Infinity, -Infinity, Number.MIN_VALUE, Number.MAX_VALUE, -Number.MAX_VALUE,
  ];
  const ints = new Int32Array(1), words = new Uint32Array(1), shorts = new Int16Array(1);
  const bytes = new Uint8Array(1), clamped = new Uint8ClampedArray(1);
  function convert(x) {
    const or = x | 0, shift = x >>> 0, not = ~~x, left = x << 1, right = x >> 1;
    ints[0] = x; words[0] = x; shorts[0] = x; bytes[0] = x; clamped[0] = x;
    return [or, shift, not, left, right, ints[0], words[0], shorts[0], bytes[0], clamped[0]];
  }
  for (let round = 0; round < 40; round++) {
    for (let at = 0; at < edges.length; at++) {
      // Mostly ordinary numbers, so that the others are the rare path.
      for (let n = 0; n < 6; n++) same((n + at + 0.75) | 0, n + at, "a number in range");
      const x = edges[at], int = reference(x);
      const got = convert(x);
      const clamp = x > 0 ? (x >= 255 ? 255 : Math.floor(x) + (x % 1 > 0.5 || (x % 1 === 0.5 && Math.floor(x) % 2 === 1) ? 1 : 0)) : 0;
      const want = [int, int < 0 ? int + 4294967296 : int, int, (int * 2) | 0, Math.floor(int / 2),
        int, int < 0 ? int + 4294967296 : int, (int << 16) >> 16, int & 255, clamp];
      for (let i = 0; i < want.length; i++) same(got[i], want[i] + 0, `conversion ${i} of ${x}`);
    }
  }
  // Indices from numbers that no array has.
  const array = [10, 20, 30];
  for (const x of edges) {
    const at = Object.is(x, -0) ? 0 : x;
    same(array[x], at === 0 ? 10 : at === 1 ? 20 : undefined, `element ${x}`);
    const integer = Number.isNaN(x) ? 0 : Math.trunc(x), from = integer < 0 ? integer + 3 : integer;
    same(array.at(x), from >= 0 && from < 3 ? array[from] : undefined, `at ${x}`);
    same("abc".charCodeAt(x), integer >= 0 && integer < 3 ? 97 + integer : NaN, `code unit ${x}`);
  }
}

// ---- 2. Values across a call on one path only ----
{
  let calls = 0;
  const rare = (x) => { calls++; return x + 1; };
  function many(a, b, c, d, e, f, g, h, step) {
    let i = a + 1, j = b + 2, k = c + 3, l = d + 4, m = e * 2, n = f * 3, o = g * 5, p = h * 7;
    if ((step & 15) === 0) {
      const t = rare(i + p);
      i += t; p -= t;
    }
    if (step % 7 === 3) n = rare(n) - rare(o);
    return a + 2 * b + 3 * c + 5 * d + 7 * e + 11 * f + 13 * g + 17 * h + 19 * i + 23 * j + 29 * k + 31 * l + 37 * m + 41 * n + 43 * o + 47 * p;
  }
  function plain(v, step) {
    const w = [v[0] + 1, v[1] + 2, v[2] + 3, v[3] + 4, v[4] * 2, v[5] * 3, v[6] * 5, v[7] * 7];
    if ((step & 15) === 0) { const t = w[0] + w[7] + 1; w[0] += t; w[7] -= t; }
    if (step % 7 === 3) w[5] = w[5] + 1 - (w[6] + 1);
    const weights = [1, 2, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37, 41, 43, 47];
    return [...v, ...w].reduce((sum, x, at) => sum + x * weights[at], 0);
  }
  for (let step = 0; step < 2000; step++) {
    const v = [0, 1, 2, 3, 4, 5, 6, 7].map((x) => ((x * 7919 + step * 104729) % 1009) - 500);
    same(many(...v, step) + 0, plain(v, step) + 0, `step ${step}`);
  }
  same(calls, 125 + 2 * 286, "calls");
}

// ---- 3. Values that change places around a loop, with calls and exceptions ----
{
  function rotate(turns, objects) {
    let a = objects[0], b = objects[1], c = objects[2], d = objects[3], x = 0.5, y = 1.5, z = 2.5, caught = 0;
    for (let i = 0; i < turns; i++) {
      const t = a; a = b; b = c; c = d; d = t;
      const s = x; x = y; y = z; z = s;
      try {
        if (i % 5 === 4) b = Object.create(b, { extra: { value: i, enumerable: true } });
        if (i % 11 === 10) throw { a, x };
      } catch (error) {
        same(error.a, a, "the object that was thrown");
        same(error.x, x, "the number that was thrown");
        caught += error.x;
      }
      d.count += x;
    }
    return [a.id, b.id, c.id, d.id, x, y, z, caught].join();
  }
  function model(turns) {
    let ids = [0, 1, 2, 3], numbers = [0.5, 1.5, 2.5], caught = 0;
    for (let i = 0; i < turns; i++) {
      ids.push(ids.shift());
      numbers.push(numbers.shift());
      if (i % 11 === 10) caught += numbers[0];
    }
    return [...ids, ...numbers, caught].join();
  }
  for (let turns = 0; turns < 90; turns++) {
    const objects = [0, 1, 2, 3].map((id) => ({ id, count: 0 }));
    same(rotate(turns, objects), model(turns), `${turns} turns`);
  }
}

console.log("ok");
