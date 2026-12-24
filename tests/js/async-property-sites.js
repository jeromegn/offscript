// Activations share feedback, but each continuation must see the live
// receiver, its current descriptors and its current prototype after await.
async function update(obj, value) {
  const before = obj.value;
  await null;
  obj.value = value;
  return [before, obj.value, obj.read(), obj.note || "-"].join("/");
}

async function main() {
  const proto = { read() { return this.value + 1; } };
  const first = Object.create(proto);
  first.value = 0;
  for (let i = 1; i <= 10; i++) {
    const actual = await update(first, i);
    if (actual !== [i - 1, i, i + 1, "-"].join("/")) throw Error(actual);
  }
  const second = Object.create(proto);
  second.value = 20;
  const left = update(first, 11);
  const right = update(second, 21);
  let writes = 0;
  Object.defineProperty(first, "value", {
    get() { return this.saved; },
    set(x) { writes++; this.saved = x * 2; },
  });
  proto.read = function () { return this.value + 100; };
  proto.note = "new";
  Object.setPrototypeOf(second, { read() { return -this.value; } });
  console.log(await left, await right, writes);
  const failing = update(second, 22);
  Object.defineProperty(second, "read", { get() { throw Error("changed"); } });
  try { await failing; } catch (error) { console.log(error.message); }
}
main();
