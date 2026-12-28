// Wave 6A regression: loop-invariant & diamond-join CastFacts propagation,
// modified-local soundness across iterations, non-null guarded loop array-length
// hoisting, and @reference_types non_collecting paths.

function sumNestedInvariant(obj, arr, outerN, innerN) {
    let total = 0;
    // obj and arr are read inside nested loops and never reassigned.
    for (let i = 0; i < outerN; i++) {
        const base = obj.scale + obj.bias;
        for (let j = 0; j < innerN; j++) {
            const idx = (i + j) % arr.length;
            total += arr[idx] + base + obj.extra;
        }
    }
    return total;
}

function mutatedLocalAcrossIterations(n) {
    // Starts as an object before the loop, then switches types inside the loop
    // (object -> array -> string -> null -> number -> object).
    // Any bogus loop-invariant CastFact propagation must fail here!
    let cur = { x: 10, y: 20 };
    let score = 0;
    for (let i = 0; i < n; i++) {
        if (cur === null) {
            score += 1;
            cur = 42;
        } else if (typeof cur === "number") {
            score += cur;
            cur = { x: i + 1, y: i + 2 };
        } else if (typeof cur === "string") {
            score += cur.length;
            cur = null;
        } else if (Array.isArray(cur)) {
            score += cur.length + cur[0];
            cur = "str" + i;
        } else {
            score += cur.x + cur.y;
            cur = [i + 3, i + 4, i + 5];
        }
    }
    return score;
}

function diamondJoinsAndLoops(flag, n) {
    const a = { k: 3, v: 7 };
    const b = { k: 5, v: 11 };
    // Same-shape ternary join followed by hot loop.
    const chosen = flag ? a : b;
    let s1 = 0;
    for (let i = 0; i < n; i++) {
        s1 += chosen.k * 2 + chosen.v;
    }

    // Nullable join: null vs object.
    const maybe = flag ? null : a;
    let s2 = 0;
    if (maybe !== null) {
        for (let i = 0; i < n; i++) {
            s2 += maybe.k + maybe.v;
        }
    }

    // Mixed non-null join: object vs string.
    const mixed = flag ? a : "hello";
    const s3 = typeof mixed === "string" ? mixed.length : mixed.v;

    return s1 + s2 + s3;
}

function forInInvariantSource(reps) {
    const src = { alpha: 1, beta: 2, gamma: 3, delta: 4 };
    let sum = 0;
    for (let r = 0; r < reps; r++) {
        for (const k in src) {
            sum += src[k];
        }
    }
    return sum;
}

function nullableArraySkipped(run) {
    let arr = null;
    if (run) {
        arr = [10, 20, 30, 40];
    }
    let total = 0;
    for (let i = 0; i < 4; i++) {
        if (run && i < arr.length) {
            total += arr[i];
        }
    }
    return total;
}

function closureAndArrayHoist(n) {
    const data = [];
    for (let i = 0; i < n; i++) {
        data.push((i * 7 + 3) & 63);
    }
    const offset = { delta: 5 };
    const add = (x) => x + offset.delta;
    let acc = 0;
    for (let round = 0; round < 5; round++) {
        for (let i = 0; i < data.length; i++) {
            acc += add(data[i]);
        }
    }
    return acc;
}

const r1 = sumNestedInvariant({ scale: 2, bias: 3, extra: 4 }, [1, 2, 3, 4, 5], 20, 15);
const r2 = mutatedLocalAcrossIterations(35);
const r3 = diamondJoinsAndLoops(true, 12) + diamondJoinsAndLoops(false, 12);
const r4 = forInInvariantSource(50);
const r5 = nullableArraySkipped(false) * 1000 + nullableArraySkipped(true);
const r6 = closureAndArrayHoist(64);
const r7 = JSON.parse(JSON.stringify(Array.from({ length: 60 }, (_, i) => "prop" + i).join(" "))).split(" ").length;
console.log([r1, r2, r3, r4, r5, r6, r7].join(","));
