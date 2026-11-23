// Reproduces 5.77x Wasm code-size blow-up (code_bytes 3,319 -> 19,159,
// wasm_bytes 6,870 -> 22,834) under --tiered (FERROSCRIPT_TIER_THRESHOLD=2
// FERROSCRIPT_TIER_ASYNC=0 FERROSCRIPT_TIER_STATS=1) despite the Finding #5 fix:
// element_bonus in src/numeric_locals.rs credits (typed_splits + typed_views) * 4
// where typed_splits = specialized.stats.unboxed_elements - outcome.stats.unboxed_elements,
// counting all already-unboxed array reads anywhere in the function — even outside
// the trivial 1-iteration loop where inline_element_split never runs.

function hugeWithOuterReads(obj, arr, n) {
    let acc = 0;
    acc += arr[0] + arr[1] + arr[2] + arr[3] + arr[4] + arr[5] + arr[6] + arr[7];
    if (obj.p0) acc = acc + 1;
    if (obj.p1) acc = acc + 1;
    if (obj.p2) acc = acc + 1;
    if (obj.p3) acc = acc + 1;
    if (obj.p4) acc = acc + 1;
    if (obj.p5) acc = acc + 1;
    if (obj.p6) acc = acc + 1;
    if (obj.p7) acc = acc + 1;
    if (obj.p8) acc = acc + 1;
    if (obj.p9) acc = acc + 1;
    if (obj.p10) acc = acc + 1;
    if (obj.p11) acc = acc + 1;
    if (obj.p12) acc = acc + 1;
    if (obj.p13) acc = acc + 1;
    if (obj.p14) acc = acc + 1;
    if (obj.p15) acc = acc + 1;
    if (obj.p16) acc = acc + 1;
    if (obj.p17) acc = acc + 1;
    if (obj.p18) acc = acc + 1;
    if (obj.p19) acc = acc + 1;
    if (obj.p0) acc = acc + 1;
    if (obj.p1) acc = acc + 1;
    if (obj.p2) acc = acc + 1;
    if (obj.p3) acc = acc + 1;
    if (obj.p4) acc = acc + 1;
    if (obj.p5) acc = acc + 1;
    if (obj.p6) acc = acc + 1;
    if (obj.p7) acc = acc + 1;
    if (obj.p8) acc = acc + 1;
    if (obj.p9) acc = acc + 1;
    if (obj.p10) acc = acc + 1;
    if (obj.p11) acc = acc + 1;
    if (obj.p12) acc = acc + 1;
    if (obj.p13) acc = acc + 1;
    if (obj.p14) acc = acc + 1;
    if (obj.p15) acc = acc + 1;
    if (obj.p16) acc = acc + 1;
    if (obj.p17) acc = acc + 1;
    if (obj.p18) acc = acc + 1;
    if (obj.p19) acc = acc + 1;
    for (let i = 0; i < n; i++) { acc = acc + 1; }
    return acc;
}

const o = {};
for (let i = 0; i < 20; i++) o["p" + i] = i;
const a = [1, 2, 3, 4, 5, 6, 7, 8];
let s = 0;
for (let i = 0; i < 20; i++) s += hugeWithOuterReads(o, a, 1);
console.log(s);
