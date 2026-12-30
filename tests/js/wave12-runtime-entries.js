// Entries of runtime operations (src/runtime_entries.rs): every shortcut's
// answer, and each change that must end it.
const out = [];
const log = (name, ...values) => out.push(`${name}: ${values.map(value => typeof value === "symbol" ? value.toString() : String(value)).join(" ")}`);
const read = (target, key) => target[key];
const write = (target, key, value) => { target[key] = value; };
const is = (value, constructor) => value instanceof constructor;
const each = (list, run) => { let last; for (let round = 0; round < 3; round++) last = list.map(run); return last.join(","); };

// Computed reads of strings, arrays and plain objects by integers.
const texts = ["abc", "déjà", "日本語", "", "x".repeat(3) + "yz" + String.fromCharCode(0x20ac), `${"left".repeat(4)}${"right".repeat(4)}`];
for (const text of texts) log("text", each([0, 1, 2, 3, 5, -1, -0, 1.5, 300], key => read(text, key)));
String.prototype[7] = "inherited";
log("text past the end", read("abc", 7), read("abcdefghi", 7));
delete String.prototype[7];
log("text past the end", read("abc", 7));
log("boxed text", read(Object("abc"), 1), read(Object("abc"), 3));

const holes = [1, , "three", undefined, null];
log("array", each([0, 1, 2, 3, 4, 5, -1, 2.5], key => read(holes, key)));
Array.prototype[1] = "from the prototype";
log("array hole", read(holes, 1), read([1.5, 2.5], 1), read([1.5, , 3.5], 1));
delete Array.prototype[1];
log("array hole", read(holes, 1));
const sparse = []; sparse[70000] = "far"; sparse[-1] = "negative";
log("sparse", read(sparse, 70000), read(sparse, 3), read(sparse, -1), read(sparse, sparse.length));

const modules = {};
for (const id of [8265, 4022, 484, 7, 0, 255, 256, 1000001, -1, -484]) write(modules, id, `module ${id}`);
log("modules", each([8265, 4022, 484, 7, 0, 255, 256, 1000001, -1, -484, 9999, 8265 + 64], key => read(modules, key)));
log("modules by text", modules["8265"], modules["-1"], Object.keys(modules).join());
Object.defineProperty(modules, 4022, { get() { return `getter ${this === modules}`; }, configurable: true });
delete modules[484];
log("modules changed", read(modules, 4022), read(modules, 484));
const inherits = Object.create(modules, { 12345: { value: "own" } });
log("inherited modules", read(inherits, 8265), read(inherits, 12345), read(inherits, 5));
Object.prototype[4099] = "root";
log("root module", read(modules, 4099), read({}, 4099), read(inherits, 4099));
delete Object.prototype[4099];
log("root module", read(modules, 4099));
log("number receivers", read(5, 1), read(true, 1), read(() => 1, 300), read(/x/, 300));
for (const missing of [null, undefined]) {
  try { read(missing, 300); } catch (error) { log("missing receiver", error.constructor.name); }
}

// Symbols that a chain lacks, then gains.
const mark = Symbol("mark"), other = Symbol("other");
class Base { }
class Middle extends Base { }
class Leaf extends Middle { }
const leaf = new Leaf;
const lacks = () => each([leaf, new Middle, {}, [], () => 1, 1, "s"], value => read(value, mark));
log("symbol", lacks());
Base.prototype[mark] = "base";
log("symbol on a prototype", lacks());
Object.prototype[mark] = "root";
log("symbol on the root", lacks());
delete Base.prototype[mark];
log("symbol deleted", lacks());
delete Object.prototype[mark];
log("symbol deleted", lacks());
Object.setPrototypeOf(Middle.prototype, { [mark]: "replaced" });
log("symbol by a new prototype", lacks());
Object.setPrototypeOf(Middle.prototype, Base.prototype);
log("symbol by the old prototype", lacks());
Object.defineProperty(Base.prototype, mark, { get() { return `getter ${this === leaf}`; }, configurable: true });
log("symbol getter", read(leaf, mark), read(leaf, mark));
delete Base.prototype[mark];
const seen = [];
Object.setPrototypeOf(Base.prototype, new Proxy({}, { get(target, key, receiver) { seen.push(key.toString(), receiver === leaf); return "trap"; } }));
log("symbol by a proxy", read(leaf, mark), read(leaf, mark), seen.join());
Object.setPrototypeOf(Base.prototype, Object.prototype);
log("symbol", lacks());

// Adding a symbol property needs the same proof.
const add = () => { const value = new Leaf; write(value, other, 1); return Object.getOwnPropertySymbols(value).length; };
log("added", add(), add(), add());
Object.defineProperty(Base.prototype, other, { set(value) { this.received = value; }, configurable: true });
log("setter", add(), add());
Object.defineProperty(Base.prototype, other, { value: 1, writable: false, configurable: true });
log("read-only", (() => { try { return add(); } catch (error) { return error.constructor.name; } })());
delete Base.prototype[other];
log("added", add(), add());
const closed = Object.preventExtensions(new Leaf);
log("closed", (() => { try { write(closed, other, 1); } catch (error) { return error.constructor.name; } return other in closed; })());

// globalThis holds many symbols.
const names = Array.from({ length: 24 }, (_, index) => Symbol.for(`wave12.${index}`));
const absent = Symbol.for("wave12.absent");
log("global", each([names[3], names[20], absent], key => read(globalThis, key)));
names.forEach((name, index) => { globalThis[name] = index; });
log("global", each([names[3], names[20], names[23], absent], key => read(globalThis, key)));
delete globalThis[names[2]];
log("global", each([names[2], names[3], names[20], names[23], absent], key => read(globalThis, key)));
globalThis[names[2]] = "again";
globalThis[absent] = "present";
log("global", each([names[2], names[3], names[20], names[23], absent], key => read(globalThis, key)));
delete globalThis[absent];
Object.prototype[absent] = "root";
log("global", read(globalThis, absent), read(globalThis, absent));
delete Object.prototype[absent];
log("global", read(globalThis, absent), read(globalThis, absent));
Object.defineProperty(globalThis, absent, { get() { return this === globalThis; }, configurable: true });
log("global getter", read(globalThis, absent));
delete globalThis[absent];
for (const name of names) delete globalThis[name];

// instanceof.
function Old() { }
const old = new Old, plain = {}, bare = Object.create(null);
const kinds = [Map, Set, Old, Base, Object, Array, Function];
const values = [plain, bare, old, leaf, new Map, [], () => 1, null, undefined, 1, "s", new Proxy({}, {}), new Proxy(new Map, {})];
const table = () => { let last; for (let round = 0; round < 3; round++) last = kinds.map(kind => values.map(value => is(value, kind) ? 1 : 0).join("")).join(" "); return last; };
log("instanceof", table());
Old.prototype = Base.prototype;
log("instanceof, a new prototype property", table());
Object.setPrototypeOf(plain, Map.prototype);
log("instanceof, a new prototype", is(plain, Map), is(plain, Set), is(plain, Object));
Object.defineProperty(Set, Symbol.hasInstance, { value: value => value === plain, configurable: true });
log("instanceof, own hasInstance", is(plain, Set), is(new Set, Set));
delete Set[Symbol.hasInstance];
log("instanceof, inherited hasInstance", is(plain, Set), is(new Set, Set));
const Bound = Map.bind(null);
log("instanceof, bound", is(plain, Bound), is({}, Bound));
for (const bad of [{}, 1, null, Math.max]) {
  try { log("instanceof, no constructor", is({}, bad)); } catch (error) { log("instanceof, no constructor", error.constructor.name); }
}

// view.byteLength.
const size = view => view.byteLength;
const total = views => { let sum = 0; for (let round = 0; round < 4; round++) for (const view of views) sum += size(view); return sum; };
const buffer = new ArrayBuffer(64);
const views = [new Uint8Array(10), new Uint8Array(buffer, 8, 16), new Uint8Array(0), new Uint8Array(buffer)];
log("views", total(views), total(views));
log("kinds", total([new Float64Array(3), new Int16Array(5), new Uint8Array(1)]));
log("other receivers", size(new DataView(buffer, 4)), size(buffer), size({ byteLength: "own" }), size({}));
class Sub extends Uint8Array { }
class Shadow extends Uint8Array { get byteLength() { return -1; } }
log("subclasses", size(new Sub(6)), size(new Shadow(6)), size(new Sub(7)));
const owned = new Uint8Array(9);
Object.defineProperty(owned, "byteLength", { value: "own" });
log("own property", size(owned), size(views[0]));
const resizable = new ArrayBuffer(8, { maxByteLength: 32 });
const tracking = new Uint8Array(resizable), fixed = new Uint8Array(resizable, 4, 4);
log("resizable", size(tracking), size(fixed));
resizable.resize(20);
log("resized", size(tracking), size(fixed));
resizable.resize(6);
log("shrunk", size(tracking), size(fixed));
const moved = new Uint8Array(12);
log("attached", size(moved));
moved.buffer.transfer();
log("detached", size(moved));
Object.defineProperty(Uint8Array.prototype, "byteLength", { get() { return "patched"; }, configurable: true });
log("patched subclass", size(views[0]), size(new Float64Array(2)));
delete Uint8Array.prototype.byteLength;
log("restored", size(views[0]));
const typedArray = Object.getPrototypeOf(Uint8Array.prototype);
const accessor = Object.getOwnPropertyDescriptor(typedArray, "byteLength");
Object.defineProperty(typedArray, "byteLength", { get() { return "replaced"; }, configurable: true });
log("replaced accessor", size(views[0]), size(new Float64Array(2)));
Object.defineProperty(typedArray, "byteLength", accessor);
log("restored", size(views[0]), size(new Float64Array(2)));

console.log(out.join("\n"));
