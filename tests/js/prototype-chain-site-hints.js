// Read sites remember the shapes along a receiver's prototype chain up to the
// object holding an inherited name. Any change at any level must be seen.
function check(label, actual, expected) {
  if (actual !== expected) throw new Error(label + ": " + actual + " !== " + expected);
}
function call(o) { return o.who(); }
function read(o) { return o.tag; }

function Base() {}
Base.prototype.who = function () { return "base"; };
Base.prototype.tag = "b";
function Middle() {}
Middle.prototype = Object.create(Base.prototype);
Middle.prototype.extra = 1;
function Leaf() { this.own = 1; }
Leaf.prototype = Object.create(Middle.prototype);
const leaf = new Leaf();
let seen = "";
for (let i = 0; i < 5; i++) seen += call(leaf) + read(leaf);
check("depth 3", seen, "basebbasebbasebbasebbaseb");

// A level in between gains the name: its shape changes.
Middle.prototype.who = function () { return "middle"; };
check("middle shadows", call(leaf), "middle");
delete Middle.prototype.who;
check("middle removed", call(leaf), "base");
Leaf.prototype.tag = "leaf proto";
check("leaf proto shadows", read(leaf), "leaf proto");
delete Leaf.prototype.tag;
check("leaf proto removed", read(leaf), "b");

// The receiver gains the name, or changes shape without it.
leaf.who = function () { return "own"; };
check("own", call(leaf), "own");
delete leaf.who;
leaf.other = 2;
check("receiver reshaped", call(leaf), "base");

// The holder replaces, redefines or loses the name.
Base.prototype.who = function () { return "replaced"; };
check("replaced", call(leaf), "replaced");
Object.defineProperty(Base.prototype, "tag", { get() { return "getter " + this.own; }, configurable: true });
check("getter", read(leaf), "getter 1");
delete Base.prototype.tag;
check("gone", read(leaf), undefined);

// Same shapes, different objects; prototypes swapped underneath.
const twin = new Leaf();
check("twin", call(twin), "replaced");
Object.setPrototypeOf(Leaf.prototype, { who() { return "swapped"; } });
check("swapped", call(twin) + call(leaf), "swappedswapped");
const deep = Object.create(Object.create(Object.create(Object.create({ tag: "deep" }))));
check("deeper than cached", read(deep) + read(deep), "deepdeep");
const proxied = Object.create(new Proxy({}, { get: (t, k) => k === "tag" ? "trap" : undefined }));
check("proxy prototype", read(proxied), "trap");
print("prototype chain site hints ok");
