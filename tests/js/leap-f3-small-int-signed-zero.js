// Regression coverage for Lane F3: small-integer boxing/pooling, -0.0 preservation,
// immediate-integer boundaries, and boxed Number wrapper identity.
function check(cond, msg) {
    if (!cond) throw new Error("FAIL: " + msg);
}
function same(actual, expected, msg) {
    if (!Object.is(actual, expected)) {
        throw new Error("FAIL: " + msg + " (got " + String(actual) + ", expected " + String(expected) + ")");
    }
}
function id(x) { return x; }

// 1. Signed zero preservation across literals, computed arithmetic, arrays, objects, and pairs.
(function testSignedZero() {
    var pz = id(0);
    var nz = id(-0);
    same(pz, 0, "literal +0");
    same(nz, -0, "literal -0");
    check(!Object.is(nz, pz), "Object.is(-0, +0) must be false");
    check(Object.is(nz, -0), "Object.is(-0, -0) must be true");
    check(1 / pz === Infinity, "1 / +0 === Infinity");
    check(1 / nz === -Infinity, "1 / -0 === -Infinity");
    check(nz === pz && pz === nz, "-0 === +0");
    check(nz == pz && pz == nz, "-0 == +0");
    check(!(nz !== pz) && !(nz != pz), "-0 !== +0 is false");
    check(!nz && Boolean(nz) === false, "-0 is falsy");

    // Computed -0.0 must never alias pooled +0.0.
    var negOne = id(-1);
    var posZero = id(0);
    var c1 = negOne * posZero;
    var c2 = posZero / negOne;
    var c3 = -posZero;
    var c4 = id(-0) + id(-0);
    var c5 = id(-0) - id(0);
    var c6 = id(0) * id(-5);
    var computed = [c1, c2, c3, c4, c5, c6];
    for (var i = 0; i < computed.length; i++) {
        same(computed[i], -0, "computed -0 #" + i);
        check(1 / computed[i] === -Infinity, "1/computed #" + i);
        check(computed[i] === 0 && 0 === computed[i], "computed -0 === 0 #" + i);
        check(computed[i] == 0 && 0 == computed[i], "computed -0 == 0 #" + i);
    }

    // Storing -0 into object properties and arrays preserves sign.
    var obj = { a: c1, b: posZero };
    obj.c = c2;
    same(obj.a, -0, "obj literal -0");
    same(obj.b, 0, "obj literal +0");
    same(obj.c, -0, "obj store -0");

    var arr = [];
    arr.push(c1);
    arr.push(posZero);
    arr[2] = c3;
    same(arr[0], -0, "array push -0");
    same(arr[1], 0, "array push +0");
    same(arr[2], -0, "array store -0");

    // Pair local retaining -0.0.
    function pairNegZero(x) {
        var s = -0;
        for (var k = 0; k < 3; k++) {
            s = s + x;
        }
        return s;
    }
    same(pairNegZero(-0), -0, "pair local -0 + -0");
    same(pairNegZero(0), 0, "pair local -0 + +0");
})();

// 2. Small-integer pool & immediate-integer boundaries.
(function testSmallIntBoundaries() {
    var cases = [
        -536870913, -536870912, -536870911,
        -32, -17, -16, -15, -2, -1,
        0, 1, 2, 15, 16, 127, 128, 255, 256, 257, 511, 512, 1023, 1024, 1025, 2048,
        536870911, 536870912, 536870913,
        2147483647, -2147483648, 4294967295, 4294967296,
        9007199254740991, -9007199254740991,
        -16.5, -1.5, -0.5, 0.5, 1.5, 255.5, 1023.5,
        Infinity, -Infinity
    ];
    for (var i = 0; i < cases.length; i++) {
        var v = cases[i];
        var box1 = id(v) + 0;
        var box2 = (id(v) * 1);
        same(box1, v, "box1 " + v);
        same(box2, v, "box2 " + v);
        check(box1 === box2 && box1 == box2, "eq " + v);
        check(!(box1 !== box2) && !(box1 != box2), "neq " + v);
    }

    // Sweep entire portable pool range [-20, 1040] for both float and int32 paths.
    var out = [];
    for (var n = -20; n <= 1040; n++) {
        var f = id(n) + 0;
        var b = (id(n) | 0);
        same(f, n, "sweep f " + n);
        same(b, n, "sweep i32 " + n);
        check(f === b && b === f && f == b, "sweep eq " + n);
        out.push(f);
    }
    check(out.length === 1061, "sweep length");
    same(out[0], -20, "sweep first");
    same(out[20], 0, "sweep zero");
    same(out[1044], 1024, "sweep 1024");
})();

// 3. Boxed Number wrappers must remain distinct objects and truthy.
(function testNumberWrappers() {
    var w0a = new Number(0);
    var w0b = new Number(0);
    var wNaN = new Number(NaN);
    var wNeg0 = new Number(-0);

    check(w0a !== 0 && !(w0a === 0), "new Number(0) !== 0");
    check(w0a == 0 && 0 == w0a, "new Number(0) == 0");
    check(w0a !== w0b && !(w0a === w0b), "distinct Number wrappers ===");
    check(w0a != w0b && !(w0a == w0b), "distinct Number wrappers ==");
    check(w0a === w0a && w0a == w0a, "same Number wrapper identity");
    check(Boolean(w0a) === true && !!w0a === true, "new Number(0) is truthy");
    check(Boolean(wNaN) === true && !!wNaN === true, "new Number(NaN) is truthy");
    check(Boolean(wNeg0) === true, "new Number(-0) is truthy");
    check(wNaN === wNaN && wNaN == wNaN, "same new Number(NaN) object equals itself");
    check(!(wNaN == NaN) && !(wNaN === NaN), "new Number(NaN) != NaN");
    w0a.tag = 77;
    check(w0a.tag === 77 && w0b.tag === undefined, "wrapper properties stay distinct");
})();
