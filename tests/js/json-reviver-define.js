// JSON.parse's reviver walk defines each revived value with
// CreateDataProperty: fast paths for Arrays and existing default data
// properties must match the complete define in every other case.
const out = [];
const show = (v) => JSON.stringify(v, (k, x) => typeof x === "number" && x !== x ? "NaN" : x);
const text = '{"a":1,"b":[1,2,{"c":3}],"d":{"e":"x","f":null},"g":[],"h":"s","0":5,"1.5":6}';
out.push(show(JSON.parse(text, (k, v) => typeof v === "number" ? v * 10 : v)));
out.push(show(JSON.parse(text, (k, v) => k === "e" ? undefined : v)));
// A reviver that freezes or seals its holder: later defines fail silently.
out.push(show(JSON.parse('{"x":1,"y":2,"z":[1,2]}', function (k, v) { if (k === "x") Object.freeze(this); return typeof v === "number" ? v + 100 : v; })));
out.push(show(JSON.parse('[1,2,3]', function (k, v) { if (k === "0") Object.freeze(this); return typeof v === "number" ? v + 1 : v; })));
out.push(show(JSON.parse('{"x":1,"y":2}', function (k, v) { if (k === "x") Object.seal(this); return typeof v === "number" ? v + 1 : v; })));
// A reviver that makes a later sibling an accessor or non-enumerable.
let getterCalls = 0;
const acc = JSON.parse('{"p":1,"q":2,"r":3}', function (k, v) {
  if (k === "p") Object.defineProperty(this, "q", { get() { getterCalls++; return 20; }, configurable: true, enumerable: true });
  if (k === "q") Object.defineProperty(this, "r", { value: 30, writable: true, enumerable: false, configurable: true });
  return typeof v === "number" ? v + 1 : v;
});
out.push(show(Object.getOwnPropertyDescriptors(acc)), getterCalls, Object.keys(acc).join("|"));
const nc = JSON.parse('{"p":1,"q":2}', function (k, v) {
  if (k === "p") Object.defineProperty(this, "q", { value: 7, writable: false, enumerable: true, configurable: false });
  return typeof v === "number" ? v + 1 : v;
});
out.push(show(Object.getOwnPropertyDescriptor(nc, "q")));
// Arrays: holes made by the reviver, a length change, an extra property.
out.push(show(JSON.parse('[1,2,3,4]', function (k, v) { if (k === "0") { delete this[1]; this.length = 3; } return v; })));
const extra = JSON.parse('[1,2]', function (k, v) { if (k === "0") this.tag = "t"; return typeof v === "number" ? -v : v; });
out.push(show(extra), extra.tag);
// A Proxy sibling: the walk defines through its trap.
const log = [];
const prox = JSON.parse('{"a":1,"b":{"c":2}}', function (k, v) {
  if (k === "a") this.b = new Proxy({ c: 2 }, { defineProperty(t, key, d) { log.push("def:" + key + "=" + d.value); return Reflect.defineProperty(t, key, d); } });
  return typeof v === "number" ? v * 2 : v;
});
out.push(show(prox), log.join("|"));
// Dictionary-mode objects and many keys.
let big = "{";
for (let i = 0; i < 40; i++) big += (i ? "," : "") + '"k' + i + '":' + i;
big += "}";
const revivedBig = JSON.parse(big, (k, v) => typeof v === "number" ? v + 1 : v);
out.push(revivedBig.k0, revivedBig.k39, Object.keys(revivedBig).length);
const deleted = JSON.parse(big, function (k, v) { if (k === "k0") { for (let i = 1; i < 20; i++) delete this["k" + i]; } return v; });
out.push(Object.keys(deleted).length, deleted.k25);
// The holder's prototype has a setter for the key: define ignores it.
let setterCalls = 0;
Object.defineProperty(Object.prototype, "zz", { set(v) { setterCalls++; }, configurable: true });
out.push(show(JSON.parse('{"zz":1}', (k, v) => typeof v === "number" ? v + 1 : v)), setterCalls);
delete Object.prototype.zz;
print(out.join("\n"));
