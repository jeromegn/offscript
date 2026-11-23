// Reproduces 5.87x Wasm code-size growth (code_bytes 2,520 -> 14,802,
// wasm_bytes 5,444 -> 17,848) under --tiered (FERROSCRIPT_TIER_THRESHOLD=2
// FERROSCRIPT_TIER_ASYNC=0 FERROSCRIPT_TIER_STATS=1) because loop_spec in
// src/numeric_locals.rs overrides size_margin(typed.copied) with margin = 1,
// duplicating 40 property accesses and inlining every site for a 1-iter loop.

function huge(obj, n) {
    let acc = 0;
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
let s = 0;
for (let i = 0; i < 20; i++) s += huge(o, 1);
console.log(s);
