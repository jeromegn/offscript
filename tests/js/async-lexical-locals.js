const log = [];
async function loops(n) {
  let sum = 0;
  for (let i = 0; i < n; i++) {
    const before = sum;
    await null;
    for (let j = 0; j < 3; j++) sum += i * j;
    if (sum < before) throw new Error("order");
  }
  return sum;
}
async function closures() {
  const fs = [];
  for (let i = 0; i < 3; i++) { await i; fs.push(() => i); }
  return fs.map(f => f()).join();
}
async function tdz() {
  try { await 0; x; } catch (e) { log.push(e.name); }
  let x = await 5;
  return x;
}
async function tryAwait() {
  let acc = 0;
  for (const v of [1, 2, 3]) {
    try { if (v === 2) throw v; acc += await v; } catch (e) { acc += 10 * e; } finally { acc += 100; }
  }
  return acc;
}
async function breaks() {
  let out = "";
  outer: for (let i = 0; i < 4; i++) {
    for (let j = 0; j < 4; j++) {
      await j;
      if (j === 2) continue outer;
      if (i === 2) break outer;
      out += i + "" + j + " ";
    }
  }
  return out;
}
async function* gen() { for (let i = 0; i < 3; i++) yield i; }
async function forAwait() { let s = 0; for await (const v of gen()) { const w = v * 2; s += w; } return s; }
async function main() {
  log.push(await loops(4), await closures(), await tdz(), await tryAwait(), await breaks(), await forAwait());
  print(log.join(" | "));
}
main();
