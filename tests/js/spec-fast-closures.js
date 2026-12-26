// Regions that call and read module-level bindings by name. Where a binding
// is may be remembered, its value may not. As a script these are global
// bindings; a module test promotes the functions between `preheat` and `run`
// (OFFSCRIPT_SPEC_EXTEND=1 OFFSCRIPT_SPEC_CAPTURES=1).
"use strict";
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
function operand(name, value, effect) {
    return { valueOf() { log.push(name); if (effect) effect(); return value; } };
}

let net = (price, discount) => price * (1 - discount);
let capped = (value, ceiling) => value > ceiling ? ceiling : value;
let rate = 2;
const bias = 3;
let scaleBy = n => n * rate + bias;

function line(o) { return net(o.price, o.discount) + capped(o.fee, 10); }
// The callees read the caller's bindings themselves.
function weighted(o) { return scaleBy(o.fee) + scaleBy(o.price) * rate; }
// Names that an inner binding shadows on one side only.
function shadowed(o, rate) { return capped(o.fee, rate) + scaleBy(o.fee); }
function block(o) { { let bias = 100; if (o.fee > 1000) return bias; } return o.fee * bias + o.price * bias; }

// Closures of one body over many environments, interleaved.
function makeAccount(open) {
    let balance = open;
    return { read: o => o.price * balance + balance, set(v) { balance = v; } };
}
const accounts = [];
function everyAccount(o) { let sum = 0; for (const a of accounts) sum += a.read(o); return sum; }

// The first read precedes initialization. The next reads must see the value.
function early(o) { return o.price * later + o.fee * later; }
let dead = 0;
try { early({ price: 1, fee: 1 }); } catch (error) { if (error instanceof ReferenceError) dead++; }
let later = 5;

const item = { price: 12, discount: 0.5, fee: 14 };
function hits() { return [line(item), weighted(item), shadowed(item, 5), block(item), everyAccount(item), early(item)].join(); }
function preheat() {
    if (!accounts.length) for (let i = 0; i < 24; i++) accounts.push(makeAccount(i));
    for (let i = 0; i < 4; i++) hits();
}

function run() {
    check("uninitialized", () => dead);
    check("hits", hits);
    check("callee replaced", () => { const old = capped; capped = v => { log.push("capped"); return -v; }; const r = line(item); capped = old; return r + "/" + line(item); });
    check("callees exchanged", () => { [net, capped] = [capped, net]; const r = line(item); [net, capped] = [capped, net]; return r + "/" + line(item); });
    // The first call's conversion replaces the second callee: once each.
    check("replaced by an operand", () => {
        const old = capped;
        const r = line({ price: operand("price", 12, () => { capped = v => { log.push("new"); return v; }; }), discount: 0.5, fee: 14 });
        capped = old;
        return r;
    });
    check("not a function", () => { const old = net; try { net = undefined; return line(item); } finally { net = old; } });
    check("callee restored", () => line(item));
    check("assigned", () => { rate = 4; return weighted(item) + "/" + shadowed(item, 5); });
    check("string", () => { rate = "3"; return weighted(item); });
    check("undefined", () => { rate = undefined; return weighted(item); });
    check("null", () => { rate = null; return weighted(item); });
    check("bigint", () => { rate = 2n; return weighted(item); });
    check("converted", () => { rate = operand("rate", 2); return weighted(item); });
    check("number again", () => { rate = 2; return weighted(item); });
    check("one environment", () => { accounts[7].set(100); return everyAccount(item); });
    check("environments in any order", () => accounts[7].read(item) + "/" + accounts[3].read(item) + "/" + accounts[7].read(item));
    check("late binding", () => { later = 6; return early(item); });
    // Other environments and collections come and go between reads.
    check("many environments", () => {
        let sum = 0;
        for (let i = 0; i < 20000; i++) sum += makeAccount(i & 7).read(item) + line(item);
        return sum;
    });
    check("after them", hits);
}

if (typeof prepareRegions === "function") {
    // Check the stable sites independently of the deliberately polymorphic
    // sites and the first, uninitialized read used by the full suite.
    prepareRegions({ preheat, run, line, weighted, hits() {
        if (line(item) !== 16 || weighted(item) !== 85) throw new Error("bad hit");
    } });
} else {
    for (let i = 0; i < 500; i++) preheat();
    run();
}
