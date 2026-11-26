// Regression coverage for Lane F3: strict/loose equality, NaN same-box identity,
// BigInt equality, literal string equality, and truthiness edge cases.
function check(cond, msg) {
    if (!cond) throw new Error("FAIL: " + msg);
}
function strictEq(a, b) { return a === b; }
function strictNeq(a, b) { return a !== b; }
function looseEq(a, b) { return a == b; }
function looseNeq(a, b) { return a != b; }
function branchStrictEq(a, b) { if (a === b) return true; return false; }
function branchStrictNeq(a, b) { if (a !== b) return true; return false; }
function branchLooseEq(a, b) { if (a == b) return true; return false; }
function branchLooseNeq(a, b) { if (a != b) return true; return false; }
function truthy(x) { if (x) return true; return false; }
function falsy(x) { if (!x) return true; return false; }

// 1. NaN === NaN and NaN == NaN MUST be false even when sharing the exact same boxed ref.
(function testNaNIdentity() {
    var x = 0 / 0;
    const y = NaN;
    var arr = [x];
    check(!(x === x) && x !== x, "local x === x");
    check(!(x == x) && x != x, "local x == x");
    check(!(y === y) && y !== y, "const NaN compared with itself");
    check(!strictEq(y, y) && !looseEq(y, y), "same NaN box passed twice");
    check(!strictEq(x, x) && strictNeq(x, x), "fn strictEq(x, x)");
    check(!looseEq(x, x) && looseNeq(x, x), "fn looseEq(x, x)");
    check(!branchStrictEq(x, x) && branchStrictNeq(x, x), "branch strictEq(x, x)");
    check(!branchLooseEq(x, x) && branchLooseNeq(x, x), "branch looseEq(x, x)");
    check(!strictEq(arr[0], arr[0]) && !looseEq(arr[0], arr[0]), "same array element NaN");
    check(!strictEq(x, y) && !looseEq(x, y), "two NaNs");
    check(!strictEq(x, 0) && !looseEq(x, 0), "NaN vs 0");
    check(!truthy(x) && falsy(x), "NaN truthiness");
})();

// 2. Nonzero small-int fast mismatch vs heap numbers, -0, strings, booleans, nullish.
(function testSmallIntEquality() {
    var negZero = -1 * 0;
    check(strictEq(0, negZero) && strictEq(negZero, 0), "0 === -0");
    check(looseEq(0, negZero) && looseEq(negZero, 0), "0 == -0");
    check(!strictEq(1, negZero) && !strictEq(negZero, 1), "1 !== -0");
    check(!strictEq(1, 1.5) && !strictEq(1.5, 1), "1 !== 1.5");
    check(strictEq(1.5, 1.5) && looseEq(1.5, 1.5), "1.5 === 1.5");
    check(!strictEq(1, "1") && looseEq(1, "1") && looseEq("1", 1), "1 vs '1'");
    check(!strictEq(0, false) && looseEq(0, false) && looseEq(false, 0), "0 vs false");
    check(!strictEq(1, true) && looseEq(1, true) && looseEq(true, 1), "1 vs true");
    check(!strictEq(0, "") && looseEq(0, "") && looseEq("", 0), "0 vs ''");
    check(!strictEq(0, null) && !looseEq(0, null) && !looseEq(null, 0), "0 vs null");
    check(!strictEq(0, undefined) && !looseEq(0, undefined) && !looseEq(undefined, 0), "0 vs undefined");
    check(looseEq(null, undefined) && looseEq(undefined, null), "null == undefined");
    check(!strictEq(null, undefined) && !strictEq(undefined, null), "null !== undefined");
    check(strictEq(null, null) && looseEq(null, null), "null == null");
    check(strictEq(undefined, undefined) && looseEq(undefined, undefined), "undefined == undefined");
})();

// 3. BigInt strict & loose equality and truthiness.
(function testBigInt() {
    var z0 = 0n;
    var z0b = BigInt(0);
    var o1 = 1n;
    var o1b = BigInt("1");
    var big1 = BigInt("9007199254740993");
    var big2 = BigInt("9007199254740992");

    check(strictEq(z0, z0b) && looseEq(z0, z0b), "0n === BigInt(0)");
    check(strictEq(o1, o1b) && looseEq(o1, o1b), "1n === BigInt('1')");
    check(!strictEq(z0, 0) && looseEq(z0, 0) && looseEq(0, z0), "0n vs 0");
    check(!strictEq(z0, -0) && looseEq(z0, -0) && looseEq(-0, z0), "0n vs -0");
    check(!strictEq(o1, 1) && looseEq(o1, 1) && looseEq(1, o1), "1n vs 1");
    check(looseEq(z0, false) && looseEq(false, z0), "0n == false");
    check(looseEq(z0, "") && looseEq("", z0), "0n == ''");
    check(looseEq(o1, true) && looseEq(true, o1) && looseEq(o1, "1"), "1n == true / '1'");
    check(!looseEq(big1, 9007199254740992), "2^53+1n != 2^53");
    check(looseEq(big2, 9007199254740992), "2^53n == 2^53");
    check(!looseEq(z0, null) && !looseEq(z0, undefined) && !looseEq(z0, NaN), "0n vs nullish/NaN");
    check(!truthy(z0) && falsy(z0) && Boolean(z0) === false, "0n falsy");
    check(truthy(o1) && !falsy(o1) && Boolean(o1) === true, "1n truthy");
    check(truthy(-1n) && !falsy(-1n), "-1n truthy");
})();

// 4. Exhaustive truthiness edge cases.
(function testTruthiness() {
    var falsyVals = [undefined, null, false, 0, -0, NaN, "", ("a").slice(1), 0n, BigInt(0)];
    for (var i = 0; i < falsyVals.length; i++) {
        check(!truthy(falsyVals[i]), "falsy branch #" + i);
        check(falsy(falsyVals[i]), "!falsy branch #" + i);
        check(Boolean(falsyVals[i]) === false, "Boolean falsy #" + i);
        check(!!falsyVals[i] === false, "!! falsy #" + i);
    }
    var rope = "a" + "b" + "c";
    var truthyVals = [
        true, 1, -1, 0.5, -0.5, Infinity, -Infinity,
        "0", "false", " ", ("x0").slice(1), rope,
        1n, -1n, {}, [], function () {}, Symbol("t"),
        new Boolean(false), new Number(0), new Number(NaN), new String("")
    ];
    for (var j = 0; j < truthyVals.length; j++) {
        check(truthy(truthyVals[j]), "truthy branch #" + j);
        check(!falsy(truthyVals[j]), "!truthy branch #" + j);
        check(Boolean(truthyVals[j]) === true, "Boolean truthy #" + j);
        check(!!truthyVals[j] === true, "!! truthy #" + j);
    }
})();

// 5. String literal equality across StaticString, Latin-1 slice, 1-char, empty, rope, UTF-16, for-in, non-strings.
(function testLiteralStringEquality() {
    function matchTag(x) {
        if (x === "div") return 1;
        if (x === "a") return 2;
        if (x === "") return 3;
        if (x === "\u2603") return 4;
        return 0;
    }
    check(matchTag("div") === 1, "static 'div'");
    check(matchTag(("xdiv").slice(1)) === 1, "sliced Latin-1 'div'");
    check(matchTag("d" + "i" + "v") === 1, "concat 'div'");
    check(matchTag(("xdiw").slice(1)) === 0, "same first char miss");
    check(matchTag(("yziv").slice(1)) === 0, "diff first char miss");
    check(matchTag("a") === 2 && matchTag(("xa").slice(1)) === 2, "1-char hit");
    check(matchTag(("xb").slice(1)) === 0, "1-char miss");
    check(matchTag("") === 3 && matchTag(("z").slice(1)) === 3, "empty string hit");
    check(matchTag("\u2603") === 4 && matchTag(("x\u2603").slice(1)) === 4, "UTF-16 hit");
    check(matchTag(("x\u2604").slice(1)) === 0, "UTF-16 miss");

    // Enumerated property key hint path.
    var rec = { div: 1, span: 2 };
    var hits = 0;
    for (var k in rec) {
        if (k === "div") hits++;
    }
    check(hits === 1, "for-in key === 'div'");

    // Non-strings must never match string literals.
    var nonStrings = [null, undefined, 0, 1, true, false, {}, [], Symbol("div"), new String("div")];
    for (var i = 0; i < nonStrings.length; i++) {
        check(matchTag(nonStrings[i]) === 0, "non-string #" + i);
    }
})();

// 6. Object/Array/Function equality preserves side-effect rules.
(function testObjectEqualitySideEffects() {
    var calls = 0;
    var o1 = { valueOf: function () { calls++; return 5; } };
    var o2 = { valueOf: function () { calls++; return 5; } };
    var a1 = [1]; a1.valueOf = function () { calls++; return 5; };
    var a2 = [1]; a2.valueOf = function () { calls++; return 5; };
    var f1 = function () {}; f1.valueOf = function () { calls++; return 5; };
    var f2 = function () {}; f2.valueOf = function () { calls++; return 5; };

    check(looseEq(o1, o1) && !looseEq(o1, o2), "obj loose eq");
    check(looseEq(a1, a1) && !looseEq(a1, a2), "arr loose eq");
    check(looseEq(f1, f1) && !looseEq(f1, f2), "fn loose eq");
    check(!looseEq(o1, null) && !looseEq(null, o1), "obj vs null");
    check(!looseEq(o1, undefined) && !looseEq(undefined, o1), "obj vs undefined");
    check(calls === 0, "no valueOf on object-object or object-nullish");
    check(looseEq(o1, 5) && calls === 1, "obj == 5 invokes valueOf once");
    check(looseEq(5, a1) && calls === 2, "5 == arr invokes valueOf once");
})();
