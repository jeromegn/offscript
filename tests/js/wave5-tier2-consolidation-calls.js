// Wave 5B regression: multi-hop call chains, native built-in & method call
// specialization (agnostic + sloppy non-agnostic), prototype monkey-patching,
// receiver checks, closures, generators, async continuations, and Error.stack.
const show = (...values) => print(values.join(" "));

let bias = 3;
function leaf(o) { return o.v + bias; }
function mid(o) { return leaf(o) * 2 + 1; }
function top(o) { return mid(o) - 2; }

function callMethod0(o, k) { return o[k](); }
function callMethod1(o, k, a) { return o[k](a); }
function callMethod2(o, k, a, b) { return o[k](a, b); }
function directStringOps(s) {
    return s.trim().toLowerCase().replace("foo", "bar").padStart(8, "_");
}
function directArrayOps(arr, needle) {
    return (arr.includes(needle) ? arr.indexOf(needle) : -1)
        + arr.slice(1, 3).join(",").length;
}
function sloppyMutators(arr) {
    arr.fill(7, 1, 3);
    arr.reverse();
    const first = arr.shift();
    arr.unshift(first + 1);
    arr.splice(2, 1, 99);
    return arr.join(":");
}
function collectionOps(map, set, mKey, sKey) {
    let seen = 0;
    map.forEach((v) => { seen += v; });
    set.forEach((v) => { seen += v; });
    return (map.has(mKey) ? map.get(mKey) : 0) + (set.has(sKey) ? 10 : 0) + seen;
}
function makeCounter(start) {
    let n = start;
    return function next(step) { n += step; return n; };
}
function* seqGen(base) {
    yield base + 1;
    yield base + 2;
    return base + 3;
}
function boom(flag) {
    if (flag) throw new Error("wave5-boom");
    return 42;
}

const arr = [10, 20, 30, 40];
const m = new Map([["a", 5], ["b", 6]]);
const s = new Set([1, 2]);
const counter = makeCounter(100);
const gen = seqGen(50);

let acc = 0;
for (let i = 0; i < 600; i++) {
    acc += top({ v: i & 7 });
    if (directStringOps("  FoO ") !== "_____bar") throw new Error("str");
    acc += directArrayOps(arr, 30);
    acc += callMethod0("AbC", "toLowerCase").length;
    acc += callMethod1(arr, "includes", 20) ? 1 : 0;
    acc += callMethod2("ab", "padStart", 4, "0").length;
    acc += Object.keys({ x: 1, y: 2 }).length;
    acc += Math.round(i + 0.5) & 3;
    acc += collectionOps(m, s, "a", 2);
    if (sloppyMutators([1, 2, 3, 4]) !== "5:7:99:1") throw new Error("mut");
    if (boom(false) !== 42) throw new Error("boom");
}
show("warm", acc, counter(5), gen.next().value);

// Live binding updates across inlined chains
bias = 10;
show("chain", top({ v: 4 }), top({ v: 0 }));

// Shadowed instance method & monkey-patched prototype method must be observed
const shadowed = {
    toLowerCase() { return "SHADOWED:" + this.tag; },
    tag: "ok",
};
show("shadow", callMethod0(shadowed, "toLowerCase"));

const origToLower = String.prototype.toLowerCase;
String.prototype.toLowerCase = function () { return "PATCHED:" + String(this); };
show("patched", callMethod0("Hi", "toLowerCase"), directStringOps("  Hi "));
String.prototype.toLowerCase = origToLower;
show("restored", callMethod0("Hi", "toLowerCase"), directStringOps("  FoO "));

// Null/undefined/proxy receivers and non-callable fallbacks
function tryCatch(fn) {
    try { return String(fn()); } catch (e) { return e.name; }
}
show("errors",
    tryCatch(() => callMethod0(null, "toLowerCase")),
    tryCatch(() => callMethod0(undefined, "toLowerCase")),
    tryCatch(() => callMethod1({ includes: 123 }, "includes", 1)),
    callMethod1(new Proxy([1, 2, 3], {}), "includes", 2));

// Closures, generators, Error.stack, and async continuation
show("closure-gen", counter(7), gen.next().value, gen.next().value);
try {
    boom(true);
} catch (e) {
    show("stack", e.message, e.stack.includes("boom"));
}

async function asyncChain(x) {
    await null;
    return top({ v: x }) + directArrayOps(arr, 20);
}
(async () => {
    let asyncTotal = 0;
    for (let i = 0; i < 60; i++) asyncTotal += await asyncChain(i & 3);
    show("async", asyncTotal);
})();
