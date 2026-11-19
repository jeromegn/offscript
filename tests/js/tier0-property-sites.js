// Run each guard before and after changing an object at the same site.
(function () {
  function same(a, b) { if (a !== b) throw Error("unexpected " + a); }
  function read(o) { return o.x; }
  function write(o, v) { "use strict"; return o.x = v; }
  function element(o, i) { return o[i]; }
  function method(o, x) { return o.m(x); }
  function warm(f) { for (let i = 0; i < 20; i++) f(); }

  const a = { x: 1 }, b = { extra: 2, x: 3 };
  warm(() => { same(read(a), 1); same(read(b), 3); });
  delete a.x;
  same(read(a), undefined);
  Object.defineProperty(a, "x", { get() { return read(b) + 1; },
    set(v) { this.seen = v; }, configurable: true });
  same(read(a), 4); same(write(a, 7), 7); same(a.seen, 7);
  const sealed = Object.seal({x: 1}); same(write(sealed, 5), 5);
  Object.freeze(sealed);
  let threw = false;
  try { write(sealed, 9); } catch (e) { threw = e instanceof TypeError; }
  same(threw, true); same(read(sealed), 5);

  const p = {x: 10, m(n) { return n + this.x; }};
  const middle = Object.create(p), child = Object.create(middle);
  warm(() => { same(read(child), 10); same(method(child, 1), 11); });
  middle.x = 15; same(read(child), 15); delete middle.x;
  Object.defineProperty(p, "x", { get() { return this === child ? 20 : 30; } });
  same(read(child), 20); same(method(child, 1), 21);
  Object.setPrototypeOf(child, {x: 4, m(n) { return this.x * n; }});
  same(method(child, 2), 8);
  let gets = 0;
  const proxy = new Proxy({x: 8}, { get(o, k) { gets++; return o[k]; } });
  same(read(proxy), 8); same(gets, 1);
  const dictionary = {};
  for (let i = 0; i < 150; i++) dictionary["p" + i] = i;
  write(dictionary, 1); same(read(dictionary), 1); delete dictionary.x;
  same(read(dictionary), undefined);
  const arr = [9, , 3]; Object.setPrototypeOf(arr, {1: 8});
  warm(() => { same(element(arr, 0), 9); same(element(arr, 1), 8); });
  same(element(arr, -1), undefined); same(element("abc", 1), "b");
  same(element(new Uint8Array([6]), 0), 6);
  same((function () { return element(arguments, 0); })(3), 3);
  function len(o) { return o.length; } same(len(arr), 3); arr.length = 0; same(len(arr), 0);

  let captured;
  function assign(f) { captured = f(); }
  assign(() => 4); same(captured, 4);
  // The RHS changes the local receiver; the saved base still owns the write.
  function change(o) { const original = o; o.x = (o = b, 12); return original.x; }
  same(change({}), 12); same(b.x, 3);
  function guarded(i) { const k = i; let ok = false; try { k++; } catch (e) { ok = e instanceof TypeError; } return ok; }
  same(guarded(1), true);
  if (typeof $262 === "object" && typeof $262.createRealm === "function") {
    const other = $262.createRealm().global;
    const obj = other.Object.create({x: 72}); same(read(obj), 72);
    same(write(obj, 13), 13); same(read(obj), 13);
  }
  console.log("property sites ok");
})();
