// Comparisons, typeof, block locals, default arguments and dense elements in
// optimized bodies. A failed check must continue from the same operation:
// earlier reads stay done, and conversions and getters run once, in order.
// The module test promotes these functions between `preheat` and `run`.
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
function operand(name, value) {
    return { valueOf() { log.push(name); return value; } };
}
// An object whose accessors log their reads.
function watched(fields) {
    const object = {};
    for (const name of Object.keys(fields)) {
        Object.defineProperty(object, name, { enumerable: true, get() { log.push(name); return fields[name]; } });
    }
    return object;
}

function same(p, q) { return p.x === q.x && p.y !== q.y; }
function sizeOf(p) { if (p.kind === "text") return p.size > 0 ? "some" : "none"; return null; }
function either(p) { return p.x == null ? p.y : p.x; }
function present(p) { return p.x != null && p.y !== null && p.x !== true; }
function typed(p) { return typeof p.x === "string" && !p.y; }
function notObject(p) { return typeof p.x !== "object" || typeof p.y === "undefined"; }
function thenable(p) { return typeof p.then === "function" && !!p.ok; }
function within(p, q) { return p.x >= q.x && p.y <= q.y; }
function capped(p) { let n = p.x; if (n > p.y) n = p.y; return n; }
function area(p) { const w = p.x, h = p.y; return w * h; }
function early(p) { if (p.x > 5) return n; const n = p.y; return n; }
function ends(p, i) { return p[i] + p[0]; }
function item(p, i) { return p.list[i] + p.x; }
const scale = (p, n = 2) => p.x * n + p.y;
function sums(p, k) { return p.x + k === p.y * 2; }

function hits() {
    const f = () => 1, kinds = [
        same({ x: 1, y: 2 }, { x: 1, y: 3 }), same({ x: "a", y: 2 }, { x: "a", y: 2 }),
        same({ x: NaN, y: 1 }, { x: NaN, y: 2 }), same({ x: 0, y: null }, { x: -0, y: undefined }),
        sizeOf({ kind: "text", size: 3 }), sizeOf({ kind: "te" + "xt", size: 0 }), sizeOf({ kind: "tex", size: 1 }), sizeOf({ kind: null, size: 1 }),
        either({ x: 4, y: 5 }), either({ x: null, y: 5 }), either({ x: undefined, y: 6 }), either({ x: 0, y: 7 }),
        present({ x: 1, y: 2 }), present({ x: true, y: 2 }), present({ x: 1, y: null }), present({ x: null, y: 2 }),
        typed({ x: "s", y: 0 }), typed({ x: "", y: "t" }), typed({ x: 1, y: 0 }),
        notObject({ x: 1, y: 1 }), notObject({ x: null, y: 1 }), notObject({ x: [], y: undefined }), notObject({ x: f, y: 1 }),
        thenable({ then: f, ok: 1 }), thenable({ then: f, ok: "" }), thenable({ then: 1, ok: 1 }),
        within({ x: 2, y: 2 }, { x: 1, y: 3 }), within({ x: NaN, y: 2 }, { x: 1, y: 3 }), within({ x: 1, y: 4 }, { x: 1, y: 3 }),
        capped({ x: 9, y: 4 }), capped({ x: 3, y: 4 }), capped({ x: NaN, y: 4 }),
        area({ x: 3, y: 4 }), early({ x: 1, y: 8 }),
        ends([1, 2, 3], 2), ends([1.5, -0], 1), ends([1, 2], -0),
        item({ list: [5, 6], x: 1 }, 1),
        scale({ x: 3, y: 1 }), scale({ x: 3, y: 1 }, 5), scale({ x: 3, y: 1 }, undefined),
        sums({ x: 3, y: 2 }, 1), sums({ x: 3, y: 2 }, 2)
    ];
    return kinds.map(show).join();
}

function run() {
    check("hits", hits);
    check("equality converts nothing", () => same({ x: operand("x", 1), y: 1 }, { x: 1, y: 2 }));
    check("equal objects", () => { const o = {}; return same({ x: o, y: 1n }, { x: o, y: 1n }); });
    check("equal symbols and bigints", () => { const s = Symbol(); return same({ x: s, y: 1n }, { x: s, y: 2n }); });
    check("equality getters", () => same(watched({ x: 1, y: 2 }), watched({ x: 1, y: 3 })));
    check("equality stops", () => same(watched({ x: 1, y: 2 }), watched({ x: 2, y: 3 })));
    check("equality null receiver", () => same(watched({ x: 1 }), null));
    check("kind getter", () => sizeOf(watched({ kind: "text", size: "2" })));
    check("size converts", () => sizeOf({ kind: "text", size: operand("size", 1) }));
    check("size bigint", () => sizeOf({ kind: "text", size: 1n }));
    check("size symbol", () => sizeOf({ kind: "text", size: Symbol() }));
    check("string object", () => sizeOf({ kind: new String("text"), size: 1 }));
    check("nullish getter", () => { let n = 0; return either({ get x() { log.push("x"); return n++ ? 1 : 0; }, y: 2 }); });
    check("nullish proxy", () => either(new Proxy({ y: 3 }, { get(t, k) { log.push(k); return t[k]; } })));
    check("present getters", () => present(watched({ x: false, y: 0 })));
    check("inherited", () => typed(Object.create({ x: "s", y: "" })));
    check("typeof getters", () => typed(watched({ x: "s", y: 1 })));
    check("typeof missing", () => notObject({}));
    check("method inherited", () => thenable(Object.assign(Object.create({ then() {} }), { ok: true })));
    check("method getter", () => thenable(watched({ then: () => 1, ok: 0 })));
    check("method absent", () => thenable({ ok: true }));
    check("method of a class", () => thenable({ then: class {}, ok: true }));
    check("method of a string", () => thenable("then"));
    check("method null receiver", () => thenable(null));
    check("bounds strings", () => within({ x: "b", y: "10" }, { x: "a", y: "9" }));
    check("bounds conversions", () => within({ x: operand("a", 2), y: operand("b", 1) }, { x: operand("c", 1), y: operand("d", 1) }));
    check("bounds undefined", () => within({ x: 1 }, { x: 1, y: 1 }));
    check("local converts", () => capped({ x: operand("x", 9), y: operand("y", 4) }) + 0);
    check("local getters", () => capped(watched({ x: 9, y: 4 })));
    check("local strings", () => capped({ x: "b", y: "a" }));
    check("product converts", () => area({ x: operand("w", 3), y: operand("h", "4") }));
    check("product mixed", () => area({ x: operand("w", 3), y: 4n }));
    check("uninitialized", () => early(watched({ x: 6, y: 1 })));
    check("uninitialized own", () => early({ x: 6, y: 1 }));
    check("initialized", () => early(watched({ x: 5, y: 1 })));
    check("string elements", () => ends(["a", "b"], 1));
    check("hole", () => ends([1, , 3], 1));
    check("inherited element", () => {
        Object.defineProperty(Array.prototype, 1, { configurable: true, get() { log.push("proto"); return 40; } });
        try { return ends([1, , 3], 1); } finally { delete Array.prototype[1]; }
    });
    check("past the end", () => ends([1, 2], 2));
    check("fraction", () => ends([1, 2], 0.5));
    check("negative", () => ends(Object.assign([1, 2], { "-1": 7 }), -1));
    check("string index", () => ends([1, 2], "1"));
    check("index converts once", () => ends([1, 2], { toString() { log.push("key"); return "1"; } }));
    check("name on array", () => ends([1, 2], "length"));
    check("typed array", () => ends(new Uint8Array([7, 8]), 1));
    check("string receiver", () => ends("xyz", 2));
    check("object receiver", () => ends({ 0: "a", k: "b" }, "k"));
    check("proxy receiver", () => ends(new Proxy([1, 2], { get(t, k) { log.push(k); return t[k]; } }), 1));
    check("null elements", () => ends(null, { toString() { log.push("key"); return "1"; } }));
    check("item getter", () => item(watched({ list: [5, 6], x: 1 }), 0));
    check("item missing list", () => item({ x: 1 }, 0));
    check("item changes x", () => { const p = { x: 1, list: [0] }; Object.defineProperty(p.list, 0, { get() { p.x = 9; return 1; } }); return item(p, 0); });
    check("default converts", () => scale({ x: operand("x", 3), y: "!" }));
    check("default null", () => scale({ x: 3, y: 1 }, null));
    check("default receiver", () => scale());
    check("sum of strings", () => sums({ x: "1", y: 5.5 }, "1"));
    check("sum converts", () => sums({ x: operand("x", 3), y: operand("y", 2) }, operand("k", 1)));
    check("hits again", hits);
}

if (typeof preparePredicates === "function") {
    preparePredicates({ hits, run, same, sizeOf, either, present, typed, notObject, thenable, within, capped, area, early, ends, item, scale, sums });
} else {
    for (let i = 0; i < 1000; i++) hits();
    run();
}
