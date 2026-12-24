// The module test promotes these same functions before running the cases.
// A failed check must never read an earlier value again or a later one early.
const WARM = 3000;
let log = [];
function show(value) {
    if (Object.is(value, -0)) return "-0";
    return typeof value === "string" ? JSON.stringify(value) : typeof value === "bigint" ? value + "n" : String(value);
}
function check(label, body) {
    log = [];
    let result;
    try { result = show(body()); } catch (error) { result = "throws " + (error instanceof Error ? error.name : error); }
    print(label + ": " + result + (log.length ? " [" + log.join(" ") + "]" : ""));
}
function warm(label, body) {
    let total = 0;
    for (let i = 0; i < WARM; i++) total += body(i % 10);
    print(label + " warm: " + total);
}
// A Number-like operand whose conversion is observable.
function operand(name, value, effect) {
    return { valueOf() { log.push(name); if (effect) effect(); return value; } };
}

function scaled(o, factor) { return o.x + o.y * factor; }
function primitive(o, factor) { return o.sideX + o.sideY * factor; }
function product(o, factor) { return o.x * factor; }
function sum(o) { return o.x + o.y; }
function repeated(o, factor) { return o.x * factor + o.x; }
function leftFirst(o, p) { return o.x + p.y * o.x; }
function inherited(o, n) { return o.count + o.rate * n; }
function proxied(o, factor) { return o.a + o.b * factor + o.a; }
function four(a, b, c, d) { return a.x * b + c.x * d; }
function reentrant(o, k) { return o.x + o.next * k; }
function readChild(unused) { return this.child.value; }

function exerciseSideExits() {
    // Keep the first read's result when the second receiver changes shape.
    const parent = { child: { value: 7 }, read: readChild };
    warm("nested fields", i => parent.read(i));
    parent.child = { get value() {
        log.push("value");
        parent.child = { value: 13 };
        return 11;
    } };
    check("nested getter", () => parent.read(0));
    check("replaced child", () => parent.read(0));
    check("receiver getter", () => ({
        get child() { log.push("child"); return { value: 17 }; },
        read: readChild
    }).read(0));

    // Changed shapes and operand types at each of the three reads.
    warm("scaled", i => scaled({ x: i, y: 2 }, 3));
    check("reordered", () => scaled({ y: 2, x: 1 }, 3));
    check("wider", () => scaled({ x: 1, y: 2, z: 9 }, 3));
    check("missing y", () => scaled({ x: 1 }, 3));
    check("dictionary", () => { const o = { x: 1, w: 0, y: 2 }; delete o.w; return scaled(o, 3); });
    check("string x", () => scaled({ x: "1", y: 2 }, 3));
    check("string y", () => scaled({ x: 1, y: "2" }, 3));
    check("string factor", () => scaled({ x: 1, y: 2 }, "3"));
    check("null and boolean", () => scaled({ x: null, y: true }, 3));
    check("bigints", () => scaled({ x: 1n, y: 2n }, 3n));
    check("mixed bigint", () => scaled({ x: operand("x", 1), y: 2n }, 3));
    check("symbol y", () => scaled({ x: operand("x", 1), y: Symbol() }, operand("factor", 3)));
    check("coercion order", () => scaled({ x: operand("x", 1), y: operand("y", 2) }, operand("factor", 3)));
    check("missing factor", () => scaled({ x: 1, y: 2 }));
    check("extra argument", () => scaled({ x: 1, y: 2 }, 3, 4));
    check("no arguments", () => scaled());
    check("null receiver", () => scaled(null, operand("factor", 3)));
    check("number receiver", () => scaled(5, 3));
    check("after exits", () => scaled({ x: 1, y: 2 }, 3));

    // A strict accessor on a primitive's prototype sees the unwrapped primitive.
    warm("primitive", i => primitive({ sideX: i, sideY: 2 }, 3));
    Object.defineProperty(Number.prototype, "sideX", { configurable: true, get() { "use strict"; log.push(typeof this); return this + 1; } });
    Object.defineProperty(Number.prototype, "sideY", { configurable: true, value: 10 });
    check("primitive getter", () => primitive(5, 3));
    delete Number.prototype.sideX;
    delete Number.prototype.sideY;

    // Negative zero, and results outside the int32 range seen while warming.
    warm("product", i => product({ x: i }, 2));
    check("zero times negative", () => product({ x: 0 }, -1));
    check("negative zero operand", () => product({ x: -0 }, 1));
    check("int32 overflow", () => product({ x: 2147483647 }, 2));
    check("inexact", () => product({ x: 2147483647 }, 2147483647));
    check("infinity times zero", () => product({ x: Infinity }, 0));
    check("fraction", () => product({ x: 0.5 }, 3));
    warm("sum", i => sum({ x: i, y: 1 }));
    check("negative zeros", () => sum({ x: -0, y: -0 }));
    check("mixed zeros", () => sum({ x: -0, y: 0 }));
    check("strings", () => sum({ x: "a", y: -0 }));

    // The first x is already read when factor's conversion replaces it. The second
    // read must see the replacement, whichever kind of change it is.
    warm("repeated", i => repeated({ x: i }, 2));
    check("write during coercion", () => { const o = { x: 5 }; return repeated(o, operand("factor", 2, () => { o.x = 100; })); });
    check("type change during coercion", () => { const o = { x: 5 }; return repeated(o, operand("factor", 2, () => { o.x = "!"; })); });
    check("delete during coercion", () => { const o = { x: 5 }; return repeated(o, operand("factor", 2, () => { delete o.x; })); });
    check("accessor during coercion", () => {
        const o = { x: 5 };
        return repeated(o, operand("factor", 2, () => {
            Object.defineProperty(o, "x", { get() { log.push("get"); return 7; } });
        }));
    });
    check("repeated getter", () => { let n = 0; return repeated({ get x() { log.push("get"); return ++n; } }, 10); });

    // The left operand keeps the value it was read with.
    warm("leftFirst", i => leftFirst({ x: i }, { y: 2 }));
    check("left value kept", () => { const o = { x: 1 }; return leftFirst(o, { y: operand("y", 2, () => { o.x = 50; }) }); });
    check("getter changes other object", () => { const o = { x: 1 }; return leftFirst(o, { get y() { log.push("y"); o.x = 50; return 2; } }); });

    // Inherited data, then an inherited getter that changes an earlier operand.
    const base = { rate: 2 };
    function child(count) { const o = Object.create(base); o.count = count; return o; }
    warm("inherited", i => inherited(child(i), 3));
    check("holder write", () => { base.rate = 4; return inherited(child(1), 3); });
    check("shadowed", () => { const o = child(1); o.rate = 5; return inherited(o, 3); });
    check("other prototype", () => { const o = child(1); Object.setPrototypeOf(o, { rate: 6 }); return inherited(o, 3); });
    check("holder getter", () => {
        Object.defineProperty(base, "rate", { configurable: true, get() { log.push("rate:" + this.count); this.count = 1000; return 7; } });
        const o = child(1);
        return inherited(o, 3) + "/" + o.count;
    });
    check("throwing getter", () => {
        Object.defineProperty(base, "rate", { configurable: true, get() { log.push("rate"); throw "stop"; } });
        return inherited(child(operand("count", 1)), operand("n", 3));
    });
    check("holder delete", () => { delete base.rate; return inherited(child(1), 3); });

    // Each trap runs once, in order, and a throw stops the later operations.
    warm("proxied", i => proxied({ a: i, b: 2 }, 3));
    function traced(failing) {
        return new Proxy({ a: 1, b: 2 }, {
            get(target, key, receiver) {
                log.push(key);
                if (key === failing) throw "no " + key;
                return Reflect.get(target, key, receiver);
            }
        });
    }
    check("proxy", () => proxied(traced(), 3));
    check("proxy throws first", () => proxied(traced("a"), operand("factor", 3)));
    check("proxy throws second", () => proxied(traced("b"), operand("factor", 3)));
    check("coercion throws", () => proxied(traced(), operand("factor", 3, () => { throw "no factor"; })));
    check("after throws", () => proxied({ a: 1, b: 2 }, 3));

    // Reassigned parameters and locals keep their current values at an exit.
    function reassigned(o, n) { n = o.x * n; const half = n / 2; n = n + half; return n + o.y; }
    warm("reassigned", i => reassigned({ x: i, y: 1 }, 2));
    check("exit after reassignment", () => reassigned({ x: 4, get y() { log.push("y"); return "!"; } }, 2));
    check("arity mismatch", () => reassigned({ x: 4, y: 1 }));

    // All four parameters stay in place, and the caller's registers survive.
    function caller(a, c) { const before = a.x, result = four(a, 2, c, 3); return [before, result, c.x].join(); }
    warm("four", i => four({ x: i }, 2, { x: 1 }, 3));
    check("caller locals", () => caller({ x: 1 }, { get x() { log.push("c"); return 10; } }));
    check("four order", () => four({ x: operand("a", 1) }, operand("b", 2), { x: operand("c", 3) }, operand("d", 4)));

    // The getter enters the same function again while its outer call has exited.
    warm("reentrant", i => reentrant({ x: i, next: 1 }, 2));
    function chain(depth) {
        return { x: depth, get next() { log.push(depth); return depth ? reentrant(chain(depth - 1), 2) : reentrant({ x: 0, next: 1 }, 1); } };
    }
    check("recursive exits", () => reentrant(chain(3), 2));

    // One body, two closures: an exit resumes with its own scope and receiver.
    function makeReader(bias) { return function (o) { return bias + o.x * this.k; }; }
    const first = { k: 2, read: makeReader(100) }, second = { k: 3, read: makeReader(200) };
    warm("closures", i => first.read({ x: i }) + second.read({ x: i }));
    check("first closure", () => first.read({ x: operand("x", 1, () => { first.k = 9; }) }));
    check("second closure", () => second.read({ get x() { log.push("nested", first.read({ x: "2" })); return 1; } }));
    // A sloppy callee's exit, by return or throw, gives the caller its strictness back.
    check("strictness after return", () => { "use strict"; first.read({ x: "1" }); Object.freeze(log).length = 0; return "assigned"; });
    check("strictness after throw", () => { "use strict"; try { first.read({ x: 1n }); } catch (error) { log.push(error.name); } Object.freeze(log).length = 0; return "assigned"; });
}

// The tiered test installs the compiled batch between warmup and execution.
if (typeof prepareSideExits === "function") prepareSideExits(exerciseSideExits);
else exerciseSideExits();
