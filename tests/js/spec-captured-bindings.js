// Captured bindings are live: an optimized body may keep a value only while
// nothing can assign it, and must fail before a read it cannot answer.
// The module test promotes the closures between `preheat` and `run`.
function makeCaptured() {
    let log = [];
    function show(value) {
        return typeof value === "string" ? JSON.stringify(value) : typeof value === "bigint" ? value + "n" : String(value);
    }
    function check(label, body) {
        log = [];
        let result;
        try { result = show(body()); } catch (error) { result = "throws " + (error instanceof Error ? error.name : error); }
        print(label + ": " + result + (log.length ? " [" + log.join(" ") + "]" : ""));
    }
    // A Number-like operand whose conversion is observable.
    function operand(name, value, effect) {
        return { valueOf() { log.push(name); if (effect) effect(); return value; } };
    }

    let scale = 2, box = { x: 1, y: 2 };
    const bias = 10;
    function linear(o) { return o.x * scale + bias; }
    function twice(o) { return o.x * scale + o.y * scale; }
    function boxed() { return box.x * box.y + box.x; }

    // Closures of one body over different environments.
    function makeCounter(count) {
        return {
            read: function (o) { return o.x * count + count; },
            write: function (value) { count = value; }
        };
    }
    const first = makeCounter(3), second = makeCounter(5);
    const each = [];
    for (let i = 1; i < 4; i++) each.push(function (o) { return o.x * i + i; });
    function nest(a) {
        return function (b) { return function (c) { return function (o) { return o.x * a + b * c; }; }; };
    }
    const nested = nest(2)(3)(4);

    // `early` leaves before the declaration, so its closure stays in the TDZ.
    function makeLate(early) {
        function read(o) { return o.x * pending + o.y; }
        if (early) return { read };
        let pending = 3;
        return { read };
    }
    const late = makeLate(false), dead = makeLate(true);

    // A captured callee, which itself reads a binding of its own closure.
    function makeHelper(k) { return function (n) { return n * k + 1; }; }
    let helper = makeHelper(2);
    function apply(o) { return helper(o.x) + o.y; }
    function makeGetter(value, early) {
        function get() { return hidden; }
        if (early) return get;
        let hidden = value;
        return get;
    }
    let current = makeGetter(4, false);
    function viaGetter(o) { return current() * o.x + o.y; }

    const point = { x: 5, y: 1 };
    function preheat() {
        for (let i = 0; i < 4; i++) {
            linear(point); twice(point); boxed();
            first.read(point); second.read(point);
            each[0](point); each[1](point); nested(point);
            late.read(point);
            helper(3); apply(point); current(); viaGetter(point);
        }
    }

    function run() {
        check("linear", () => linear(point));
        check("assigned", () => { scale = 3; return linear(point); });
        check("shared binding", () => twice(point));
        check("string binding", () => { scale = "4"; return linear(point); });
        check("undefined binding", () => { scale = undefined; return linear(point); });
        check("null binding", () => { scale = null; return linear(point); });
        check("boolean binding", () => { scale = true; return linear(point); });
        check("bigint binding", () => { scale = 2n; return linear({ x: 3n }); });
        check("symbol binding", () => { scale = Symbol(); return linear({ x: operand("x", 1) }); });
        check("restored", () => { scale = 2; return linear(point); });

        // The multiplication has read `scale` when its left operand's
        // conversion assigns it. The second read sees the new value.
        check("assigned in conversion", () => twice({ x: operand("x", 5, () => { scale = 100; }), y: 1 }));
        check("assigned in getter", () => { scale = 2; return twice({ get x() { log.push("x"); scale = 7; return 1; }, y: 1 }); });
        check("binding converts once", () => { scale = operand("scale", 6); return linear(point); });
        check("both conversions", () => twice({ x: operand("x", 1), y: operand("y", 2) }));
        scale = 2;

        check("object binding", () => boxed());
        check("replaced object", () => { box = { y: 5, x: 4 }; return boxed(); });
        check("binding replaced by getter", () => {
            const old = box = { get x() { log.push("x"); box = { x: 100, y: 200 }; return 3; }, y: 4 };
            return boxed() + (box === old ? " same" : " replaced");
        });
        check("null object", () => { box = null; return boxed(); });

        check("first closure", () => first.read(point));
        check("second closure", () => second.read(point));
        check("written through sibling", () => { first.write(7); return first.read(point) + "/" + second.read(point); });
        check("written during read", () => second.read({ x: operand("x", 2, () => second.write(50)) }));
        check("other closure during read", () => first.read({ get x() { log.push(second.read({ x: "1" })); return 1; } }));
        check("iterations", () => each.map(read => read(point)).join());
        check("nested", () => nested(point) + "/" + nest(1)(1)(1)(point));

        check("initialized", () => late.read(point));
        check("uninitialized", () => dead.read({ get x() { log.push("x"); return 1; }, get y() { log.push("y"); return 1; } }));
        check("uninitialized before conversion", () => dead.read({ x: operand("x", 1), y: 1 }));
        check("uninitialized again", () => dead.read(point));
        check("still initialized", () => late.read(point));

        check("helper", () => apply(point));
        check("helper of another closure", () => { helper = makeHelper(10); return apply(point); });
        check("different helper", () => { helper = n => { log.push("called"); return n; }; return apply(point); });
        check("helper converts", () => { helper = makeHelper(2); return apply({ x: operand("x", 5), y: 1 }); });
        check("helper binding converts", () => { helper = makeHelper(operand("k", 3)); return apply(point); });
        check("no helper", () => { helper = null; return apply({ x: 1, get y() { log.push("y"); return 1; } }); });
        check("getter", () => viaGetter(point));
        check("getter of another closure", () => { current = makeGetter("6", false); return viaGetter(point); });
        check("uninitialized getter", () => { current = makeGetter(0, true); return viaGetter({ get x() { log.push("x"); return 1; }, y: 1 }); });
        check("getter restored", () => { current = makeGetter(4, false); return viaGetter(point); });
    }
    return { preheat, run };
}

if (typeof prepareCaptured === "function") {
    prepareCaptured(makeCaptured());
} else {
    const cases = makeCaptured();
    for (let i = 0; i < 1000; i++) cases.preheat();
    cases.run();
}
