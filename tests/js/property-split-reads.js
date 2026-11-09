// Named property reads that feed arithmetic return an unboxed pair through a
// cached own-slot read (src/element_reads.rs, `fs_property_split_at`). Every
// value kind, receiver kind and shape change must read as the generic path.
function diff(a, b) { return a.x - b.x; }
function scaled(o, k) { return o.v * k + o.w; }
function sum(list) {
  let t = 0;
  for (let i = 0; i < list.length; i++) {
    const o = list[i];
    t += o.x * o.y;
  }
  return t;
}

const plain = { x: 5, y: 2 };
const other = { y: 1, x: 3 };
let out = [];
for (let i = 0; i < 4; i++) out.push(diff(plain, other), diff(other, plain));
console.log(out.join(" "));

// Same shape, different keys at different sites.
const p = { v: 3, w: 4 };
out = [];
for (let i = 0; i < 3; i++) out.push(scaled(p, i));
console.log(out.join(" "));

// Value kinds: strings concatenate, BigInts stay BigInts, undefined is NaN.
console.log(scaled({ v: 2, w: "s" }, 3), scaled({ v: 2n, w: 1n }, 3n), scaled({ v: 2 }, 3));
console.log(diff({ x: "7" }, { x: 2 }), diff({ x: null }, { x: true }), diff({}, { x: 1 }));
try { scaled({ v: 2n, w: 1 }, 3n); } catch (e) { console.log(e.constructor.name); }

// Accessors (own and inherited), valueOf, and evaluation order.
const log = [];
const getter = { get x() { log.push("get"); return 10; } };
const inherited = Object.create({ x: 6 });
const valued = { x: { valueOf() { log.push("valueOf"); return 4; } } };
for (let i = 0; i < 3; i++) {
  out = [diff(getter, plain), diff(inherited, plain), diff(valued, plain)];
}
console.log(out.join(" "), log.join(","));
const order = { a: 1, get b() { this.a = 100; return 2; } };
console.log(order.a - order.b, order.b - order.a);

// Proxies, primitives, functions and arrays as receivers.
const proxy = new Proxy({}, { get(_, key) { return key === "x" ? 9 : undefined; } });
function fn() {}
fn.x = 4;
const arr = [1, 2];
arr.x = 8;
console.log(diff(proxy, plain), "abc".length * 2, diff(fn, plain), diff(arr, plain));
try { diff(null, plain); } catch (e) { console.log(e.constructor.name); }
try { diff(undefined, plain); } catch (e) { console.log(e.constructor.name); }

// Shapes that change inside the loop: added, deleted, redefined properties.
const items = [];
for (let i = 0; i < 6; i++) items.push({ x: i, y: 2 });
console.log(sum(items));
items[2].z = 1;
delete items[3].y;
Object.defineProperty(items[4], "x", { get() { return 100; } });
items[5].x = "q";
console.log(sum(items));
const frozen = Object.freeze({ x: 3, y: 3 });
items.push(frozen);
console.log(sum(items), sum([frozen, frozen]));
// Dictionary-mode objects.
const big = {};
for (let i = 0; i < 100; i++) big["k" + i] = i;
big.x = 2;
big.y = 21;
console.log(sum([big, big]));
