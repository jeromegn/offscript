// Speculative parameter-kind feedback and guarded numeric typed entries:
// correctness across guard pass/fail, reassignment, closure capture,
// `arguments` aliasing, default expressions, observable coercions, and
// in-loop unboxed element reads (numeric Array, boxed Array, TypedArrays,
// holes, prototype getters, detached buffers, and Proxies).

function sumTo(n) {
    let s = 0;
    for (let i = 0; i < n; i++) s += i;
    return s;
}

// Reassigned to another number, and reassigned to a non-number.
function reassignNumeric(x, n) {
    x = x + 1;
    let s = 0;
    for (let i = 0; i < n; i++) s += x;
    return s;
}

function reassignMixed(x, n) {
    let s = 0;
    for (let i = 0; i < n; i++) s += x;
    if (n === 3) x = "done";
    return typeof x === "string" ? x + ":" + s : s;
}

// Captured by a closure (read and mutated).
function capturedParam(x, n) {
    const read = () => x;
    const bump = () => { x += 10; };
    let s = 0;
    for (let i = 0; i < n; i++) s += read();
    bump();
    return [s, read()];
}

// Read and mutated through `arguments` (sloppy mapped arguments and strict).
function sloppyArguments(a, b) {
    let s = 0;
    for (let i = 0; i < b; i++) s += a;
    arguments[0] = a + 5;
    return [s, a, arguments[0]];
}

function strictArguments(a, b) {
    "use strict";
    let s = 0;
    for (let i = 0; i < b; i++) s += a;
    arguments[0] = a + 5;
    return [s, a, arguments[0]];
}

// Defaulted parameters with observable side effects.
const sideLog = [];
function defaultOnly(x = (sideLog.push("d1"), 4)) {
    let s = 0;
    for (let i = 0; i < x; i++) s += i;
    return s;
}

function defaultSecond(a, b = (sideLog.push("d2:" + a), 3)) {
    let s = 0;
    for (let i = 0; i < a; i++) s += b;
    return s;
}

// Guard failure must execute generic body with zero duplicate observable effects.
function addPair(a, b) {
    return a + b;
}

function guardFailLoop(a, n) {
    let s = 0;
    for (let i = 0; i < n; i++) s += a;
    return s;
}

// In-loop element reads feeding arithmetic and lazy locals.
function sumElements(arr, n) {
    let s = 0;
    for (let i = 0; i < n; i++) {
        let v = arr[i];
        s = s + v;
    }
    return s;
}

function sumElementsDirect(arr, n) {
    let s = 0;
    for (let i = 0; i < n; i++) s += arr[i];
    return s;
}

// Warm every function past tier-up with numeric arguments.
let warm = 0;
const numArr = [1, 2, 3, 4, 5];
const f32Small = new Float32Array([1.5, 2.5, 3.5, 4.5]);
const f64Small = new Float64Array([10.25, 20.5, 30.75, 40.0]);
const f64Large = new Float64Array(4096);
for (let i = 0; i < f64Large.length; i++) f64Large[i] = (i & 7) * 0.5;

for (let i = 0; i < 400; i++) {
    warm += sumTo(5);
    warm += reassignNumeric(2, 4);
    warm += reassignMixed(2, 2);
    warm += capturedParam(3, 2)[0];
    warm += sloppyArguments(2, 2)[0];
    warm += strictArguments(2, 2)[0];
    warm += defaultOnly(3);
    warm += defaultSecond(2, 5);
    warm += addPair(i, 1);
    warm += guardFailLoop(2, 3);
    warm += sumElements(numArr, 5);
    warm += sumElementsDirect(f32Small, 4);
    warm += sumElementsDirect(f64Small, 4);
}
console.log("warm", warm);

// Numeric edge values: -0, NaN, floats, large integers.
console.log("edges", Object.is(addPair(-0, -0), -0), Number.isNaN(addPair(NaN, 1)), addPair(1.5, 2.25), addPair(1e12, 5));

// Reassignment after warmup (including non-number reassignment).
console.log("reassign", reassignNumeric(10, 3), reassignMixed(5, 3), reassignMixed("a", 2));

// Closure capture after warmup (numeric and guard-fail string).
console.log("captured", capturedParam(4, 3).join(","), capturedParam("x", 2).join(","));

// `arguments` aliasing after warmup (numeric and guard-fail).
console.log("args", sloppyArguments(3, 2).join(","), strictArguments(3, 2).join(","), sloppyArguments("p", 2).join(","));

// Defaults after warmup (omitted -> side effect runs once).
console.log("defaults", defaultOnly(), defaultSecond(2), sideLog.join("|"));

// Guard failure with observable valueOf / toString / Proxy / BigInt.
const obs = [];
const objA = { valueOf() { obs.push("A"); return 7; } };
const objB = { valueOf() { obs.push("B"); return 8; } };
const objN = { valueOf() { obs.push("N"); return 2; } };
console.log("guard-fail", addPair(objA, objB), addPair("hi", 3), addPair(1n, 2n), guardFailLoop(objA, 3), guardFailLoop(5, objN), obs.join(","));

// Element reads: dense numeric Array, small/large TypedArrays, boxed Array, holes, OOB, getter, Proxy.
console.log("elem-num", sumElements(numArr, 5), sumElementsDirect(f32Small, 4), sumElementsDirect(f64Small, 4), sumElementsDirect(f64Large, 16));

const boxedArr = [1, 2, "x", 4];
console.log("elem-boxed", sumElements(boxedArr, 4), sumElementsDirect(boxedArr, 4));

const holey = [1, 2, 3, 4];
delete holey[2];
console.log("elem-hole", Number.isNaN(sumElements(holey, 4)), Number.isNaN(sumElementsDirect(holey, 4)));

// Prototype property visible through hole.
let protoHits = 0;
Object.defineProperty(Array.prototype, 2, {
    configurable: true,
    get() { protoHits++; return 100; },
});
console.log("elem-proto", sumElements(holey, 4), sumElementsDirect(holey, 4), protoHits);
delete Array.prototype[2];

// Out-of-bounds on TypedArray returns undefined -> NaN.
console.log("elem-oob", Number.isNaN(sumElements(f32Small, 5)), Number.isNaN(sumElementsDirect(f64Small, 5)));

// Proxy trap fires exactly once per read.
let proxyReads = 0;
const prox = new Proxy([10, 20, 30], {
    get(target, prop, receiver) {
        if (prop === "0" || prop === "1" || prop === "2") proxyReads++;
        return Reflect.get(target, prop, receiver);
    },
});
console.log("elem-proxy", sumElements(prox, 3), sumElementsDirect(prox, 3), proxyReads);

// Negative and fractional indices via guard-fail on loop counter/arg.
function readAt(arr, idx) {
    let s = 0;
    for (let i = 0; i < 2; i++) s += arr[idx];
    return s;
}
for (let i = 0; i < 400; i++) readAt(numArr, 1);
const keyedObj = { "-1": 5, "1.5": 9 };
console.log("elem-key", readAt(keyedObj, -1), readAt(keyedObj, 1.5), readAt(numArr, -0));
