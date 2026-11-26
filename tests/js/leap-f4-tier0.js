function assertEq(actual, expected, label) {
    if (actual !== expected) {
        throw new Error(label + ": expected " + String(expected) + ", got " + String(actual));
    }
}

// 1. Small-integer arithmetic boundary & overflow cases (2^29 - 1 = 536870911, -2^29 = -536870912)
function arith(a, b) {
    return [a + b, a - b, a * b, -a, ~a, a & b, a | b, a ^ b, a << b, a >> b, a >>> b, a | 0, a >>> 0];
}
const MAX_SI = 536870911;
const MIN_SI = -536870912;

let r = arith(MAX_SI, 1);
assertEq(r[0], 536870912, "MAX_SI + 1 overflows small int cleanly");
assertEq(r[1], 536870910, "MAX_SI - 1");
assertEq(r[2], 536870911, "MAX_SI * 1");
assertEq(r[3], -536870911, "-MAX_SI");
assertEq(r[4], -536870912, "~MAX_SI");

r = arith(MIN_SI, 1);
assertEq(r[0], -536870911, "MIN_SI + 1");
assertEq(r[1], -536870913, "MIN_SI - 1 overflows small int cleanly");
assertEq(r[3], 536870912, "-MIN_SI overflows small int cleanly");
assertEq(r[10], 1879048192, "MIN_SI >>> 1");
assertEq(r[12], 3758096384, "MIN_SI >>> 0");

// -0 preservation for Neg and Mul!
function negVal(x) { return -x; }
function mulVal(a, b) { return a * b; }
assertEq(Object.is(negVal(0), -0), true, "-0 via Neg");
assertEq(Object.is(negVal(-0), 0), true, "-(-0) === +0");
assertEq(Object.is(mulVal(0, -1), -0), true, "0 * -1 === -0");
assertEq(Object.is(mulVal(-1, 0), -0), true, "-1 * 0 === -0");
assertEq(Object.is(mulVal(0, 5), 0), true, "0 * 5 === +0");
assertEq(mulVal(-32768, -32768), 1073741824, "-32768 * -32768");
assertEq(mulVal(32768, 32768), 1073741824, "32768 * 32768");
assertEq(mulVal(100000, 100000), 10000000000, "large small-int mul falls back to f64");

// 2. Comparisons & $after_predicate fusion (JumpFalse, JumpTrue, Return, NaN, -0, strings, valueOf)
function cmpAll(a, b) {
    let flags = 0;
    if (a < b) flags |= 1;
    if (a <= b) flags |= 2;
    if (a > b) flags |= 4;
    if (a >= b) flags |= 8;
    if (!(a < b)) flags |= 16;
    if (!(a <= b)) flags |= 32;
    if (!(a > b)) flags |= 64;
    if (!(a >= b)) flags |= 128;
    return flags;
}
function retLt(a, b) { return a < b; }
function retLe(a, b) { return a <= b; }
function retGt(a, b) { return a > b; }
function retGe(a, b) { return a >= b; }
const order = [];
const left = { valueOf() { order.push("left"); return 3; } };
const right = { valueOf() { order.push("right"); return 5; } };
assertEq(retLe(left, right), true, "comparison coerces objects");
assertEq(order.join(","), "left,right", "comparison preserves coercion order");

assertEq(cmpAll(3, 5), 1 | 2 | 64 | 128, "cmp 3 vs 5");
assertEq(cmpAll(5, 5), 2 | 8 | 16 | 64, "cmp 5 vs 5");
assertEq(cmpAll(7, 5), 4 | 8 | 16 | 32, "cmp 7 vs 5");
assertEq(cmpAll(NaN, 5), 16 | 32 | 64 | 128, "cmp NaN vs 5");
assertEq(cmpAll(5, NaN), 16 | 32 | 64 | 128, "cmp 5 vs NaN");
assertEq(cmpAll(-0, 0), 2 | 8 | 16 | 64, "cmp -0 vs +0");
assertEq(cmpAll("a", "b"), 1 | 2 | 64 | 128, "cmp strings");
assertEq(retLt(1, 2), true, "retLt");
assertEq(retLe(2, 2), true, "retLe");
assertEq(retGt(3, 2), true, "retGt");
assertEq(retGe(2, 3), false, "retGe");

// 3. Truthiness & ! / !! normalization across every JS value kind
function toBoolNot(x) { return !x; }
function toBoolDoubleNot(x) { return !!x; }
function branchTruth(x) { return x ? 1 : 0; }
function branchFalsy(x) { return !x ? 0 : 1; }

const falsy = [undefined, null, false, 0, -0, NaN, "", 0n];
const truthy = [true, 1, -1, 42, 0.5, Infinity, -Infinity, "a", "0", {}, [], function() {}, 1n, Symbol("s")];
for (let i = 0; i < falsy.length; i++) {
    assertEq(toBoolNot(falsy[i]), true, "!falsy[" + i + "]");
    assertEq(toBoolDoubleNot(falsy[i]), false, "!!falsy[" + i + "]");
    assertEq(branchTruth(falsy[i]), 0, "branchTruth falsy[" + i + "]");
    assertEq(branchFalsy(falsy[i]), 0, "branchFalsy falsy[" + i + "]");
}
for (let i = 0; i < truthy.length; i++) {
    assertEq(toBoolNot(truthy[i]), false, "!truthy[" + i + "]");
    assertEq(toBoolDoubleNot(truthy[i]), true, "!!truthy[" + i + "]");
    assertEq(typeof toBoolDoubleNot(truthy[i]), "boolean", "typeof !!truthy[" + i + "]");
    assertEq(branchTruth(truthy[i]), 1, "branchTruth truthy[" + i + "]");
    assertEq(branchFalsy(truthy[i]), 1, "branchFalsy truthy[" + i + "]");
}

// 4. Bitwise & arithmetic fallback with BigInt / objects / strings
function bitOps(a, b) {
    return [a & b, a | b, a ^ b, a << b, a >> b, ~a];
}
const bi = bitOps(0b1010n, 0b1100n);
assertEq(bi[0], 0b1000n, "bigint &");
assertEq(bi[1], 0b1110n, "bigint |");
assertEq(bi[2], 0b0110n, "bigint ^");
assertEq(bi[3], 40960n, "bigint <<");
assertEq(bi[4], 0n, "bigint >>");
assertEq(bi[5], -11n, "bigint ~");

let mixedBigIntThrew = false;
try { bitOps(1, 2n); } catch (e) { mixedBigIntThrew = e instanceof TypeError; }
assertEq(mixedBigIntThrew, true, "mixed Number & BigInt throws TypeError");

// Increment / decrement on boundary & non-number
function incDec(x) {
    let a = x;
    let b = ++a;
    let c = --a;
    return [b, c];
}
assertEq(incDec(MAX_SI)[0], 536870912, "inc MAX_SI");
assertEq(incDec(MIN_SI)[1], -536870912, "inc/dec MIN_SI");
assertEq(incDec("41")[0], 42, "inc string");

// 5. Hot loops crossing backedge promotion window + eval
function hotSum(n) {
    let s = 0;
    for (let i = 0; i <= n; i++) {
        s = (s + ((i * 3) ^ (i >> 1))) & 65535;
    }
    return s;
}
let total = 0;
for (let r = 0; r < 200; r++) total += hotSum(100);
assertEq(hotSum(100), 15392, "hotSum exact result");
assertEq(total, 200 * hotSum(100), "hotSum deterministic across promotion");

if (typeof globalThis.eval === "function") {
    const indirect = globalThis.eval;
    const evFn = indirect("(function(k) { let s = 0; for (let i = 0; i < 60; i++) s += (i + k) & 31; return s; })");
    let evTotal = 0;
    let evExpected = 0;
    for (let r = 0; r < 100; r++) {
        evTotal += evFn(r);
        for (let i = 0; i < 60; i++) evExpected += (i + r) & 31;
    }
    assertEq(evTotal, evExpected, "eval function deterministic");
}

function* scan(limit) {
    let n = 0;
    do {
        const step = yield n;
        n += step;
    } while (n <= limit);
    return !(n < limit);
}
const iter = scan(4);
assertEq(iter.next().value, 0, "generator starts");
assertEq(iter.next(2).value, 2, "generator resumes into backedge");
assertEq(iter.next(2).value, 4, "generator reaches comparison boundary");
const ended = iter.next(1);
assertEq(ended.done, true, "generator leaves loop");
assertEq(ended.value, true, "generator returns fused comparison");

async function asyncScan(limit) {
    let total = 0;
    for (let i = 0; i < limit; i++) {
        const value = await i;
        if (value >= 2 && value <= 4) total += value;
    }
    return total;
}
asyncScan(6).then(total => {
    assertEq(total, 9, "await resumes before comparison and backedge");
    console.log("leap-f4-tier0 ok");
});
