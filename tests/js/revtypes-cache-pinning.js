// Demonstrates tier-up / lazy-native cache pinning when param_feedback is
// omitted from the per-batch cache key (src/units/tier_up_cache.rs:156,
// src/units/lazy_native_cache.rs:48). Run 1 warms hotLoop with string args
// ("a", "3") into a shared FERROSCRIPT_CACHE_DIR; Run 2 runs the numeric
// workload hotLoop(1, 500000) x 20 against that same cache and stays pinned
// on the unspecialized generic batch (901.9M vs 398.4M instructions, 2.26x
// slower than a fresh cache).
//
// Standalone run (both base and branch print the same output):
function hotLoop(x, n) {
    let s = 0;
    for (let i = 0; i < n; i++) s = s + x;
    return s;
}

let s = "";
for (let i = 0; i < 10; i++) s = hotLoop("a", "3");
let total = 0;
for (let i = 0; i < 10; i++) total += hotLoop(1, 100);
console.log(s, total);
