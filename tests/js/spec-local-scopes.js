// Functions with an environment of their own, whose optimized region keeps
// the bindings in registers. A failed assumption starts the ordinary body
// from its top, which must see untouched arguments and run every effect
// once. A module test can promote the functions between `preheat` and `run`
// (OFFSCRIPT_SPEC_EXTEND=1 OFFSCRIPT_SPEC_SCOPES=1).
// Sloppy scripts alias n to arguments[1]. Modules have strict parameters.
function aliased(o, n) {
    n = o.x * n;
    if (n < 0) { arguments[1] = 5; return n + arguments.length; }
    return n + o.y;
}
function makeLocalScopes() {
    "use strict";
    let log = [];
    function show(value) {
        return typeof value === "string" ? JSON.stringify(value) : typeof value === "bigint" ? value + "n" : Object.is(value, -0) ? "-0" : String(value);
    }
    function check(label, body) {
        log = [];
        let result;
        try { result = show(body()); } catch (error) { result = "throws " + (error instanceof Error ? error.name : error); }
        print(label + ": " + result + (log.length ? " [" + log.join(" ") + "]" : ""));
    }
    function operand(name, value, effect) {
        return { valueOf() { log.push(name); if (effect) effect(); return value; } };
    }

    // Destructuring gives a function its own environment.
    function area(o) { const { x, y } = o; return x * y; }
    function renamed(o) { const { x: a, y: b = 7 } = o; let sum = a + b; sum = sum * a; return sum; }
    function parameters({ x, y }, scale) { return (x + y) * scale; }
    // A cold arm captures bindings and parameters that the warm path assigns.
    function captured(o, n) {
        let total = o.x * n;
        if (total < 0) return () => (n = n + 1, total = total + n, total + "/" + n);
        n = n + 1;
        total = total + n;
        return total;
    }
    // Every closure needs a new environment, also after the region retires.
    function counter(o, start) {
        if (o.x === 0) return { next: () => ++start, get: () => start };
        return o.x + start;
    }
    // A binding outside, one environment further than the function's own.
    let factor = 3;
    function outside(o) { const { x, y } = o; return x * factor + y; }
    function early(o, unready) {
        const { x } = o;
        if (unready) return later;
        const later = x + o.y;
        return later * x;
    }
    const receiver = {
        bias: 100,
        method(o) { const { x, y } = o; return x * y + this.bias; },
    };
    // A callee with its own environment, inlined into a plain caller.
    function twice(o) { return area(o) + area(o); }
    function strict(o) {
        const { x, y } = o;
        if (x < 0) throw new RangeError("negative " + (() => x)());
        return x - y;
    }
    // A cached value, computed by a closure when absent.
    let cache = 0;
    function cached(o) { if (cache === 0) { cache = [1, 2].map(n => n * o.x).length; } return cache + o.x; }

    const point = { x: 6, y: 4 };
    function hits() {
        return [area(point), renamed(point), parameters(point, 2), captured(point, 3), counter(point, 1),
            outside(point), early(point), aliased(point, 2), receiver.method(point), twice(point),
            strict(point), cached(point)].join();
    }
    function preheat() { for (let i = 0; i < 4; i++) hits(); }

    function run() {
        check("hits", hits);
        check("getters run once", () => area({ get x() { log.push("x"); return 6; }, get y() { log.push("y"); return 4; } }));
        check("operands convert once", () => area({ x: operand("x", 6), y: operand("y", 4) }));
        check("strings", () => outside({ x: "6", y: "4" }) + "/" + parameters({ x: "6", y: 4 }, 2));
        check("bigints", () => area({ x: 6n, y: 4n }));
        check("null pattern", () => area(null));
        check("undefined pattern", () => area());
        check("null parameter pattern", () => parameters(null, 1));
        check("primitive pattern", () => area("text"));
        check("default used", () => renamed({ x: 2 }) + "/" + renamed({ x: 2, y: undefined }) + "/" + renamed({ x: 2, y: null }));
        check("missing argument", () => parameters(point));

        check("captured", () => { const f = captured({ x: -6 }, 3); return [f(), f(), captured({ x: -6 }, 3)()].join(); });
        check("captured converts", () => { const f = captured({ x: operand("x", -6) }, 3); return [f(), f()].join(); });
        check("assigned parameter", () => captured({ x: 6 }, "3") + "/" + captured({ x: 6 }, 3));
        check("separate closures", () => {
            const a = counter({ x: 0 }, 1), b = counter({ x: 0 }, 10);
            a.next(); a.next(); b.next();
            return a.get() + "/" + b.get();
        });
        check("outside changes", () => { factor = 5; const result = outside(point); factor = 3; return result; });
        check("outside changes in a getter", () => {
            const result = outside({ get x() { log.push("x"); factor = 10; return 6; }, y: 4 });
            factor = 3;
            return result;
        });
        check("uninitialized", () => early(point, true));
        check("aliased", () => aliased({ x: -6 }, 2) + "/" + aliased(point, 2) + "/" + aliased({ x: 1, y: 1 }));
        check("receiver", () => receiver.method.call({ bias: 1 }, point) + "/" + receiver.method.call({ bias: operand("bias", 2) }, point));
        check("no receiver", () => (0, receiver.method)(point));
        check("inlined converts", () => twice({ x: operand("x", 6), y: 4 }));
        check("inlined null", () => twice(null));
        check("throws", () => strict({ x: -1, y: 1 }));
        check("cold cache", () => { cache = 0; return cached(point) + "/" + cached(point); });
        check("exhausted", () => { function dive() { return area(point) + dive(); } return dive(); });

        // More misses than a region survives, and hits afterwards.
        check("retired", () => {
            const seen = new Set();
            for (let i = 1; i <= 40; i++) {
                seen.add(area({ x: "6", y: 4 })).add(area(point));
                const f = captured({ x: -1 }, i);
                if (f() !== 1 + "/" + (i + 1)) return "wrong " + i;
            }
            return [...seen].join();
        });
        check("finally", hits);
    }
    return { preheat, run, hits, area, renamed, parameters, captured, counter, outside, early, aliased, receiver, twice, strict, cached, point };
}

if (typeof prepareRegions === "function") {
    prepareRegions(makeLocalScopes());
} else {
    const cases = makeLocalScopes();
    for (let i = 0; i < 1000; i++) cases.preheat();
    cases.run();
}
