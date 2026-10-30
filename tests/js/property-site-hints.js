// Named reads, method lookups and stores keep a slot hint per site. Hints
// are only hints: every shape, prototype and descriptor change must still
// read and write the current property.
function check(label, actual, expected) {
  if (actual !== expected) throw new Error(label + ": " + actual + " !== " + expected);
}
function readX(o) { return o.x; }
function readM(o) { return o.m(); }
function writeX(o, v) { o.x = v; }

// One site, many shapes with the name at different slots.
const shapes = [{x: 1}, {a: 0, x: 2}, {a: 0, b: 0, x: 3}, {x: 4, a: 0}];
let sum = 0;
for (let i = 0; i < 40; i++) sum += readX(shapes[i % 4]);
check("polymorphic read", sum, 100);
for (let i = 0; i < 4; i++) writeX(shapes[i], 10 + i);
check("polymorphic write", shapes.map(readX).join(), "10,11,12,13");

// Prototype methods: shadowing, replacement, deletion and accessors.
function Point(x) { this.x = x; }
Point.prototype.m = function () { return "proto" + this.x; };
const p = new Point(1);
check("proto method", readM(p) + readM(p), "proto1proto1");
p.m = function () { return "own"; };
check("own shadows", readM(p), "own");
delete p.m;
check("own removed", readM(p), "proto1");
Point.prototype.m = function () { return "replaced"; };
check("replaced", readM(p), "replaced");
Object.defineProperty(Point.prototype, "m", { get() { return () => "getter" + this.x; }, configurable: true });
check("getter", readM(p), "getter1");
delete Point.prototype.m;
Object.prototype.m = function () { return "object"; };
check("grand prototype", readM(p), "object");
delete Object.prototype.m;
let missing = false;
try { readM(p); } catch (e) { missing = e instanceof TypeError; }
check("missing", missing, true);
Object.setPrototypeOf(p, { m() { return "swapped"; } });
check("swapped prototype", readM(p), "swapped");

// Stores: setters, frozen objects, new properties, dictionary objects.
let set = 0;
const withSetter = Object.create({ set x(v) { set = v; } });
writeX(withSetter, 5);
check("setter", set + ":" + Object.keys(withSetter).length, "5:0");
const frozen = Object.freeze({x: 1});
writeX(frozen, 2);
check("frozen", readX(frozen), 1);
const fresh = {};
writeX(fresh, 7);
check("added", readX(fresh), 7);
const dict = {x: 1, y: 2};
delete dict.y;
writeX(dict, 8);
check("dictionary", readX(dict), 8);

// Exotic receivers at the same sites.
check("proxy", readX(new Proxy({}, { get: () => "trap" })), "trap");
check("string wrapper", readX(Object.assign(new String("s"), {x: "w"})), "w");
check("array", readX(Object.assign([], {x: "arr"})), "arr");
check("function", readX(Object.assign(function () {}, {x: "fn"})), "fn");
print("property site hints ok");
