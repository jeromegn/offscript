// Calls that an optimized region replaces by the callee's own operations.
// The region must notice every other callee, receiver, binding and operand,
// and must then make the whole call once. A module test promotes the
// functions between `preheat` and `run` (OFFSCRIPT_SPEC_EXTEND=1).
function makeRegionCalls() {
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

    let half = n => n / 2;
    let clamp = (n, top) => n > top ? top : n;
    // Two callees, one of them with a branch.
    function pair(o) { return half(o.x) + clamp(o.y, 10); }
    // A callee of a callee, and the same callee twice.
    let outer = o => half(o.x) + 1;
    function nested(o) { return outer(o) * outer(o); }
    // Results of different types join.
    let pick = o => o.x > 3 ? o.y : null;
    function picked(o) { return pick(o) === null ? -1 : pick(o) + o.x; }
    // Missing and extra arguments.
    let second = (a, b) => b === undefined ? a : b;
    function short(o) { return second(o.x) + second(o.x, o.y, o.z); }
    // An arm that has not run while the feedback was collected.
    let strictly = o => { if (o.x < 0) throw new RangeError("negative"); return o.x + o.y; };
    function guarded(o) { return strictly(o) * 2; }
    let rare = n => { log.push("rare"); return n * 100; };
    function cold(o) { if (o.x < 0) return rare(o.y) + this.bias; return o.x * o.y; }
    const colder = { cold, bias: 7 };

    // Closures of one body over different environments.
    function makeScale(k, early) {
        const scale = n => n * factor;
        if (early) return scale;
        let factor = k;
        return scale;
    }
    let scale = makeScale(3);
    function scaled(o) { return scale(o.x) + scale(o.y); }

    class Point {
        constructor(x, y) { this.x = x; this.y = y; }
        sum() { return this.x + this.y; }
        twice() { return this.sum() * 2; }
    }
    function method(p) { return p.sum() + p.x; }
    function deeper(p) { return p.twice() + p.y; }

    const point = { x: 6, y: 4 }, instance = new Point(6, 4);
    function hits() {
        return [pair(point), nested(point), picked(point), short(point), guarded(point),
            colder.cold(point), scaled(point), method(instance), deeper(instance)].join();
    }
    function preheat() { for (let i = 0; i < 4; i++) hits(); }

    function run() {
        check("hits", hits);
        check("both arms", () => pair({ x: 6, y: 40 }) + "/" + pair({ y: 4, x: 6 }));
        check("first callee converts", () => pair({ x: operand("x", 6), y: 4 }));
        check("second callee converts", () => pair({ x: 6, y: operand("y", 40) }));
        check("string operand", () => pair({ x: "6", y: "4" }));
        check("bigint operand", () => pair({ x: 6n, y: 4 }));
        check("getters run once", () => pair({ get x() { log.push("x"); return 6; }, get y() { log.push("y"); return 4; } }));
        // The first call's conversion replaces the second callee.
        check("callee replaced by an operand", () => {
            const old = clamp;
            const result = pair({ x: operand("x", 6, () => { clamp = n => { log.push("new"); return n; }; }), y: 40 });
            clamp = old;
            return result;
        });
        check("replaced callee", () => {
            const old = half;
            half = n => { log.push("half"); return n; };
            const result = pair(point) + "/" + nested(point);
            half = old;
            return result;
        });
        check("bound callee", () => {
            const old = half;
            half = function (n) { return n * this.by; }.bind({ by: 5 });
            const result = pair(point) + "/" + nested(point);
            half = old;
            return result;
        });
        check("native callee", () => { const old = half; half = Math.sqrt; const result = pair({ x: 16, y: 1 }); half = old; return result; });
        check("proxy callee", () => {
            const old = half;
            half = new Proxy(old, { apply(target, self, list) { log.push("apply"); return target(...list); } });
            const result = nested(point);
            half = old;
            return result;
        });
        check("no callee", () => { const old = clamp; try { clamp = undefined; return pair(point); } finally { clamp = old; } });
        check("class callee", () => { const old = half; try { half = class {}; return pair(point); } finally { half = old; } });

        check("nested converts", () => nested({ x: operand("x", 6), y: 4 }));
        check("other join", () => picked({ x: 1, y: 4 }) + "/" + picked({ x: 5, y: null }) + "/" + picked({ x: 5, y: "s" }));
        check("optional argument", () => short({ x: 1, y: undefined, z: 9 }) + "/" + short({ x: 1, y: null }));
        check("throws in callee", () => guarded({ x: -1, y: 4 }));
        check("after the throw", () => guarded(point));
        check("cold arm", () => colder.cold({ x: -1, y: 4 }));
        check("cold arm converts", () => colder.cold({ x: operand("x", -1), y: operand("y", 4) }));
        check("cold arm without receiver", () => cold({ x: -1, y: 4 }));
        check("warm arm", () => colder.cold(point));

        check("other closure", () => { scale = makeScale(5); return scaled(point); });
        check("binding converts", () => { scale = makeScale(operand("k", 2)); return scaled(point); });
        check("uninitialized binding", () => { scale = makeScale(5, true); return scaled(point); });
        check("closure restored", () => { scale = makeScale(3); return scaled(point); });

        check("method", () => method(instance) + "/" + deeper(instance));
        check("method of another shape", () => method({ y: 1, x: 2, sum: Point.prototype.sum }));
        check("method on a primitive", () => {
            Object.defineProperty(Number.prototype, "sum", { configurable: true, value: Point.prototype.sum });
            try { return method(5); } finally { delete Number.prototype.sum; }
        });
        check("own method", () => { const p = new Point(6, 4); p.sum = function () { log.push("own"); return this.y; }; return method(p) + "/" + deeper(p); });
        check("arrow as method", () => { const p = new Point(6, 4); p.sum = () => typeof this; return method(p); });
        check("subclass", () => { class Far extends Point { sum() { log.push("far"); return super.sum() * 10; } } return method(new Far(6, 4)) + "/" + deeper(new Far(6, 4)); });
        check("replaced method", () => {
            const old = Point.prototype.sum;
            Point.prototype.sum = function () { log.push("sum"); return this.x; };
            const result = method(instance) + "/" + deeper(instance);
            Point.prototype.sum = old;
            return result;
        });
        check("deleted method", () => {
            const old = Point.prototype.sum;
            delete Point.prototype.sum;
            try { return method(instance); } finally { Point.prototype.sum = old; }
        });
        check("no receiver", () => method(null));

        // At the limit the inlined call must fail like a real one.
        check("exhausted", () => { function dive() { return pair(point) + dive(); } return dive(); });
        check("after exhaustion", hits);
    }
    return { preheat, run, hits, pair, nested, guarded, cold: o => colder.cold(o), scaled, method, point, instance };
}

if (typeof prepareRegions === "function") {
    prepareRegions(makeRegionCalls());
} else {
    const cases = makeRegionCalls();
    for (let i = 0; i < 1000; i++) cases.preheat();
    cases.run();
}
