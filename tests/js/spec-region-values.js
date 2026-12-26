// Inherited data, lengths and integer operations in optimized regions. A
// failed check resumes before the instruction that found it, so conversions
// and getters run once and in order. A module test promotes the functions
// between `preheat` and `run` (OFFSCRIPT_SPEC_EXTEND=1).
function makeRegionValues() {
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
    function operand(name, value) {
        return { valueOf() { log.push(name); return value; } };
    }

    class Base {}
    Base.prototype.weight = 3;
    class Item extends Base { constructor(count) { super(); this.count = count; } }
    Item.prototype.price = 5;
    function cost(o) { return o.price * o.count + o.count; }
    function heavy(o) { return o.weight * o.count - o.count; }

    function last(list) { return list.length - 1; }
    function total(o) { return o.list.length + o.text.length; }

    function mask(o) { return (o.x & 7) | (o.y << 2); }
    function mix(o) { return (o.x ^ o.y) + (o.y >> 1) + (o.x >>> 1); }
    function whole(o) { return (o.x | 0) + (o.y >>> 0); }
    function signs(o) { return -o.x + +o.y; }

    const item = new Item(2), numbers = { x: 13, y: 6 }, sized = { list: [1, 2], text: "abc" };
    function hits() {
        return [cost(item), heavy(item), last([1, 2, 3]), total(sized), mask(numbers), mix(numbers), whole(numbers), signs(numbers)].join();
    }
    function preheat() { for (let i = 0; i < 4; i++) hits(); }

    function run() {
        check("hits", hits);
        check("own shadows inherited", () => { const o = new Item(2); o.price = 50; return cost(o); });
        // The interpreter refills the site for this shape between the calls.
        check("own record in the same site", () => { const o = new Item(2); o.price = 50; return [cost(o), cost(o), cost(item), cost(item), cost(o)].join(); });
        check("shadowed on a prototype", () => { Item.prototype.weight = 4; try { return heavy(item); } finally { delete Item.prototype.weight; } });
        check("inherited again", () => heavy(item));
        check("changed prototype value", () => { Item.prototype.price = 6; return cost(item); });
        check("inherited string", () => { Item.prototype.price = "7"; return cost(item); });
        check("inherited undefined", () => { Item.prototype.price = undefined; return cost(item); });
        check("inherited getter", () => {
            Object.defineProperty(Item.prototype, "price", { configurable: true, get() { log.push("price"); return this.count; } });
            return cost(item);
        });
        check("deleted", () => { delete Item.prototype.price; return cost(item); });
        check("restored", () => { Item.prototype.price = 5; return cost(item); });
        check("other prototype", () => { const o = new Item(2); Object.setPrototypeOf(o, { price: 9 }); return cost(o); });
        check("null prototype", () => { const o = new Item(2); Object.setPrototypeOf(o, null); return cost(o); });
        check("proxy receiver", () => cost(new Proxy(item, { get(target, key) { log.push(key); return target[key]; } })));

        check("lengths", () => [last([]), last("abcd"), last(new Array(7)), last("a" + String(12345678)), last([, ,])].join());
        check("sparse length", () => { const list = [1]; list.length = 4294967295; return last(list); });
        check("own length", () => last({ length: 8 }) + "/" + last({ length: "8" }) + "/" + last({}));
        check("length getter", () => last({ get length() { log.push("length"); return 4; } }));
        check("length converts", () => last({ length: operand("length", 4) }));
        check("function and typed array", () => last(function (a, b) {}) + "/" + last(new Uint8Array(5)));
        check("array subclass", () => { class List extends Array {} const list = new List(); list.push(1, 2, 3); return last(list); });
        check("array proxy", () => last(new Proxy([1, 2], { get(target, key) { log.push(key); return target[key]; } })));
        check("String object", () => last(new String("xyz")));
        check("no length", () => last(null));
        check("string for the list", () => total({ list: "ab", text: [1] }));

        check("integers", () => [[-1, -1], [4294967295, 2147483648], [1.9, -1.9], [NaN, Infinity], [-0, 1e21], [2 ** 53, 33]]
            .map(([x, y]) => [mask({ x, y }), mix({ x, y }), whole({ x, y })].join("/")).join());
        check("bits convert in order", () => mask({ x: operand("x", 13), y: operand("y", 6) }));
        check("mixed operands", () => mix({ x: "13", y: true }) + "/" + mix({ x: null, y: undefined }));
        check("bigints", () => mask({ x: 13n, y: 6n }));
        check("whole bigint", () => whole({ x: 1n, y: 1 }));
        check("symbol", () => mix({ x: Symbol(), y: 1 }));
        check("signs", () => signs({ x: 0, y: -0 }) + "/" + signs({ x: "3", y: "4" }) + "/" + signs({ x: -0, y: null }));
        check("negative zero", () => signs({ x: 0, y: -0 }));
        check("signs convert in order", () => signs({ x: operand("x", 1), y: operand("y", 2) }));
        check("plus on a bigint", () => signs({ x: 1n, y: 1n }));
        check("finally", hits);
    }
    return { preheat, run, hits, cost, last, total, mask, item, numbers, sized, Item };
}

if (typeof prepareRegions === "function") {
    prepareRegions(makeRegionValues());
} else {
    const cases = makeRegionValues();
    for (let i = 0; i < 1000; i++) cases.preheat();
    cases.run();
}
