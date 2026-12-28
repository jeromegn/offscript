// Wave 5A regression: PreserveAll gc_alloc_raw & internal cold helpers under
// moving GC pressure, SIMD string/typed-array helpers, and hot runtime calls.

function makeRecord(i, tag) {
    return {
        a: i,
        b: i * 1.5 + 0.25,
        c: tag + ":" + i,
        d: [i & 255, (i + 1) & 255, (i + 2) & 255],
    };
}

function polymorphicRead(obj, fallback) {
    return (obj.a || 0) + (obj.extra || fallback);
}

function exerciseAllocAndColdPaths(n) {
    let g0 = 11, g1 = 22, g2 = 33, g3 = 44;
    let f0 = 1.25, f1 = 2.5, f2 = 3.75, f3 = 5.0;
    const kept = [];
    let total = 0;

    for (let i = 0; i < n; i++) {
        // Trigger many inline allocations + moving GC slow-path (`gc_alloc_raw`).
        const rec = makeRecord(i, "item");
        if ((i & 31) === 0) {
            kept.push(rec);
        }
        // Alternate shapes to force IC misses / cold slow-path helpers.
        let probe;
        if ((i & 7) === 0) {
            probe = { a: i, extra: 7, z: "slow" };
        } else if ((i & 7) === 1) {
            probe = { extra: 3, a: i };
        } else {
            probe = rec;
        }
        total += polymorphicRead(probe, 5);
        // Exercise string search / SIMD paths + runtime calls.
        const idx = rec.c.indexOf(":");
        total += idx;
        if (i === 0) {
            g0 += 1; f0 += 0.5;
        }
    }

    // Verify kept live GC objects survived moving collections intact.
    let keptCheck = 0;
    for (let i = 0; i < kept.length; i++) {
        const r = kept[i];
        keptCheck += r.a + r.d[1] + (r.c === ("item:" + r.a) ? 1 : 0);
    }

    // Verify scalar / float locals stayed uncorrupted across all slow calls.
    const liveScalars = g0 + g1 + g2 + g3;
    const liveFloats = f0 + f1 + f2 + f3;
    return [total, kept.length, keptCheck, liveScalars, liveFloats];
}

const out = exerciseAllocAndColdPaths(4000);
console.log(out.join(","));
