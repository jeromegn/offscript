// Read and method sites that a consolidated unit answers in line, and the
// changes that must stop them.
const run = (f, n = 400) => { let last; for (let i = 0; i < n; i++) last = f(i); return last; };

// Methods of typed arrays.
const views = [Uint8Array, Int16Array, Float64Array, Uint8ClampedArray].map((View) => View.from([1, 2, 3, 4]));
const viewSum = (view) => view.subarray(1, 3).length + view.indexOf(3) + view.slice(2).length + view.join("").length;
console.log(run((i) => viewSum(views[i % views.length])));
{
  const read = (view) => view.subarray;
  const original = run((i) => read(views[i % 4]));
  const typed = Object.getPrototypeOf(Uint8Array.prototype);
  console.log(original === typed.subarray);
  Uint8Array.prototype.subarray = "kind";
  console.log(read(views[0]), read(views[1]) === original);
  delete Uint8Array.prototype.subarray;
  console.log(read(views[0]) === original);
  views[0].subarray = "own";
  console.log(read(views[0]), read(views[1]) === original);
  delete views[0].subarray;
  Object.defineProperty(typed, "subarray", { get() { return this.length; }, configurable: true });
  console.log(read(views[0]), read(views[1]));
  Object.defineProperty(typed, "subarray", { value: original, writable: true, configurable: true });
  console.log(read(views[0]) === original);
  const other = Object.setPrototypeOf(new Uint8Array(2), { subarray: "swapped" });
  console.log(read(other), read(Object.setPrototypeOf(new Uint8Array(2), null)), read(new DataView(new ArrayBuffer(2))));
  class Buf extends Uint8Array { subarray() { return "derived"; } }
  console.log(new Buf(3).subarray(), run(() => new Buf(3).slice(1).length, 50));
  console.log(typeof read(new Proxy(new Uint8Array(1), {})), read({ subarray: 1 }), read([]), read("text"));
}

// byteLength with a buffer that changes.
{
  const size = (view) => { let n = 0; for (let i = 0; i < view.byteLength; i++) n++; return n; };
  const view = new Uint8Array(new ArrayBuffer(8), 2);
  console.log(run(() => size(view)));
  structuredClone(view.buffer, { transfer: [view.buffer] });
  console.log(size(view));
  const resizable = new ArrayBuffer(4, { maxByteLength: 8 });
  const tracking = new Uint8Array(resizable);
  run(() => size(tracking));
  resizable.resize(6);
  console.log(size(tracking));
  const moved = Object.create(Uint8Array.prototype, { byteLength: { value: 3 } });
  console.log(size(moved));
  const patched = new Uint8Array(5);
  Object.defineProperty(patched, "byteLength", { value: 1 });
  console.log(size(patched), size(new Uint8Array(5)));
}

// Names that neither the receiver nor its prototypes have.
{
  class Base { m() {} }
  class Leaf extends Base { constructor() { super(); this.a = 1; } }
  const leaf = new Leaf(), plain = { a: 1 };
  const ask = (o) => o.missing;
  console.log(run((i) => ask(i % 2 ? leaf : plain)));
  Base.prototype.missing = "base";
  console.log(ask(leaf), ask(plain));
  delete Base.prototype.missing;
  console.log(ask(leaf));
  Object.prototype.missing = "root";
  console.log(ask(leaf), ask(plain));
  delete Object.prototype.missing;
  console.log(ask(leaf), ask(plain));
  Object.setPrototypeOf(Base.prototype, { missing: "inserted" });
  console.log(ask(leaf), ask(plain));
  Object.setPrototypeOf(Base.prototype, Object.prototype);
  leaf.missing = "own";
  console.log(ask(leaf), ask(new Leaf()));
  Object.defineProperty(Object.prototype, "missing", { get() { return `getter ${this.a}`; }, configurable: true });
  console.log(ask(plain), ask(new Leaf()));
  delete Object.prototype.missing;
}

// Receivers that are not in a variable, and collections.
{
  const box = { inner: { value: 1, get twice() { return this.value * 2; } } };
  const chain = (b) => b.inner.value + b.inner.twice + (b.inner.absent === undefined ? 1 : 0);
  console.log(run(() => chain(box)));
  box.inner.absent = 1;
  console.log(chain(box), chain({ inner: { value: 5, twice: 1 } }));
  const holder = { map: new Map([["k", 1]]), set: new Set([1]), weak: new WeakMap(), pattern: /k/ };
  const key = {};
  holder.weak.set(key, 2);
  const uses = (h) => h.map.get("k") + (h.set.has(1) ? 1 : 0) + h.weak.get(key) + (h.pattern.test("k") ? 1 : 0);
  console.log(run(() => uses(holder)));
  const get = Map.prototype.get;
  Map.prototype.get = function (k) { return 10 * get.call(this, k); };
  console.log(uses(holder));
  Map.prototype.get = get;
  holder.map.get = () => 100;
  console.log(uses(holder));
  delete holder.map.get;
  holder.map = new Proxy({}, { get: () => () => 7 });
  console.log(uses(holder));
  holder.map = new Proxy(new Map(), {});
  try { uses(holder); } catch (error) { console.log(error.constructor.name); }
}

// Getters whose value is a binding of an outer scope (compiled modules).
{
  const make = (depth) => {
    const at0 = `d${depth}`;
    const wrap = () => { const at1 = at0 + "'"; return () => { const at2 = at1 + "'"; return { get a() { return at0; }, get b() { return at1; }, get c() { return at2; } }; }; };
    return wrap()();
  };
  const all = [make(0), make(1)];
  console.log(run((i) => { const o = all[i & 1]; return `${o.a} ${o.b} ${o.c}`; }));
  let late = {};
  const exportsObject = { get value() { return later; } };
  try { run(() => exportsObject.value, 1); } catch (error) { console.log(error.constructor.name); }
  let later = 3;
  console.log(run(() => exportsObject.value), typeof late);
}
