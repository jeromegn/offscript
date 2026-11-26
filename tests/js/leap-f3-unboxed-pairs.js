// Regression coverage for Lane F3: unboxed pair locals, unary ToNumeric/inc/dec
// pair paths, unboxed pair array stores, and numeric return paths.
function check(cond, msg) {
    if (!cond) throw new Error("FAIL: " + msg);
}
function same(actual, expected, msg) {
    if (!Object.is(actual, expected)) {
        throw new Error("FAIL: " + msg + " (got " + String(actual) + ", expected " + String(expected) + ")");
    }
}

// 1. Parameter countdown loop (`while (n-- > 0)`) with Numbers, BigInt, string, object, Symbol.
(function testCountdownPairs() {
    function countdown(n, step) {
        var acc = 0;
        while (n-- > 0) {
            acc += n * step;
        }
        return acc;
    }
    check(countdown(10, 3) === 135, "countdown numeric");
    check(countdown(0, 3) === 0, "countdown zero");
    check(countdown(-0, 3) === 0, "countdown -0");
    check(countdown(NaN, 3) === 0, "countdown NaN");
    check(countdown("5", 2) === 20, "countdown numeric string");

    function countdownBigInt(n) {
        var log = [];
        while (n-- > 0n) {
            log.push(n);
        }
        return log;
    }
    var bi = countdownBigInt(3n);
    check(bi.length === 3 && bi[0] === 2n && bi[1] === 1n && bi[2] === 0n, "countdown BigInt");

    function incLoop(n, limit) {
        var sum = 0;
        while (n < limit) {
            sum += n;
            ++n;
        }
        return sum;
    }
    check(incLoop(0, 10) === 45, "prefix ++ numeric");
    // On first iteration sum is 0 and n is "1", so sum += n concatenates to "01",
    // then ++n coerces n to 2 -> "01234".
    check(incLoop("1", 5) === "01234", "prefix ++ from string preserves concat then numeric transition");

    function preIncLoop(n, limit) {
        var sum = 0;
        while (++n < limit) {
            sum += n;
        }
        return sum;
    }
    check(preIncLoop("0", 5) === 10, "pre-inc ++ coerces string to number before sum");

    // Object with valueOf side effect must be coerced once per ToNumeric.
    var calls = 0;
    var boxedCount = { valueOf: function () { calls++; return 3; } };
    check(countdown(boxedCount, 1) === 3, "countdown object valueOf");
    check(calls === 1, "valueOf called once before pair becomes numeric");

    // Symbol must throw TypeError in ToNumeric.
    var threw = false;
    try { countdown(Symbol("x"), 1); } catch (e) { threw = e instanceof TypeError; }
    check(threw, "countdown Symbol throws TypeError");
})();

// 2. Storing pair locals and split arithmetic results into dense & transitioning arrays.
(function testPairArrayStores() {
    function fillFromPair(arr, out) {
        var s = 0;
        for (var i = 0; i < arr.length; i++) {
            s = s + arr[i];
            out[i] = s;
        }
        return s;
    }

    var denseOut = [0, 0, 0, 0];
    var r1 = fillFromPair([1, 2, 3, 4], denseOut);
    check(r1 === 10 && denseOut.join(",") === "1,3,6,10", "dense numeric pair store");

    // Mid-loop transition from Number to String must box earlier numbers intact.
    var transOut = [0, 0, 0, 0];
    var r2 = fillFromPair([1, 2, "x", 4], transOut);
    check(r2 === "3x4", "transition return value");
    check(transOut[0] === 1 && transOut[1] === 3 && transOut[2] === "3x" && transOut[3] === "3x4",
        "transition dense->boxed array preserves earlier elements");

    // Direct arithmetic-result array store (`out[i] = arr[i] + 1`).
    function storeAddOne(arr, out) {
        for (var i = 0; i < arr.length; i++) {
            out[i] = arr[i] + 1;
        }
    }
    var addOut = [0, 0, 0];
    storeAddOne([10, -0, "a"], addOut);
    check(addOut[0] === 11 && addOut[1] === 1 && addOut[2] === "a1", "direct pair arith store");

    // Signed zero preserved through pair store into numeric array.
    var negOut = [1];
    function storeNegZero(x, out) {
        var s = -0;
        s = s + x;
        out[0] = s;
        return s;
    }
    same(storeNegZero(-0, negOut), -0, "storeNegZero return");
    same(negOut[0], -0, "storeNegZero element");

    // Frozen array strict store from pair local must throw TypeError.
    function strictPairStore(arr, out) {
        "use strict";
        var s = 0;
        s = s + arr[0];
        out[0] = s;
    }
    var frozen = Object.freeze([1]);
    var threw = false;
    try { strictPairStore([5], frozen); } catch (e) { threw = e instanceof TypeError; }
    check(threw && frozen[0] === 1, "strict frozen pair store throws");
})();

// 3. Numeric-return & bitwise-return functions in direct and dynamic calls.
(function testNumericReturns() {
    function bitCombine(a, b) {
        return (a | b) ^ 1;
    }
    function addMixed(a, b) {
        return a + b;
    }
    function sumPair(arr) {
        var s = 0;
        for (var i = 0; i < arr.length; i++) s += arr[i];
        return s;
    }
    var total = 0;
    for (var i = 0; i < 100; i++) {
        total += bitCombine(i, 6);
        total += addMixed(i, 1);
        total += sumPair([1, 2, 3]);
    }
    check(total === 10908, "numeric return accumulation");
    var funcs = [bitCombine, addMixed];
    var dynamicTotal = 0;
    for (var j = 0; j < 100; j++) dynamicTotal += funcs[j & 1](j, 6);
    check(dynamicTotal === 5454, "dynamic numeric returns");
    check(addMixed("hi-", 5) === "hi-5", "addMixed string");
    check(addMixed(1n, 2n) === 3n, "addMixed bigint");
    check(sumPair([1, "a"]) === "1a", "sumPair string fallback");
    same(addMixed(-0, -0), -0, "addMixed -0");
})();
