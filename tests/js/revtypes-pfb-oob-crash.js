// Reproduces a Wasm out-of-bounds memory fault crash in fs_tier0_record_params
// in default mode (no --tiered flag, no env vars) via eval().
// fs_tier0_feedback_window matches "PFB1" (0x50464231) in the deferred
// 0-parameter function's string literal, and fs_tier0_record_params reads the
// unclamped $pcount (0x00ffffff) from bytes 4..8, corrupting linear memory
// until trapping with an out-of-bounds memory access.

if (typeof globalThis.eval === "function") {
    const crash = (0, eval)(`(function make() {
        function g0() { return "\\u4231\\u5046\\uFFFF\\u00FFAAAA"; }
        return g0;
    })()`);
    for (let i = 0; i < 1050; i++) crash();
}
console.log("survived");
