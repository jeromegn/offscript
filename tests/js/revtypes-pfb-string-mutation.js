// Reproduces in-place mutation of immutable JS string literals in default mode
// (no --tiered flag, no env vars) via eval() and new Function().
// fs_tier0_feedback_window reads scope_keys_ptr + scope_keys_count * 8 without
// checking that the function has a param-feedback trailer (parameters > 0),
// matches "PFB1" (0x50464231) in the deferred function's string literal, sets
// PARAM_FEEDBACK_OPEN, and fs_tier0_record_params then ORs KIND_UNDEFINED
// (0x100) into linear memory at bytes 8..12 of the immutable string literal.

if (typeof globalThis.eval === "function") {
    const gEval = (0, eval)(`(function make() {
        function g0() { return "\\u4231\\u5046\\u0001\\u0000AAAA"; }
        return g0;
    })()`);
    const savedEval = gEval();
    const beforeEval = savedEval.charCodeAt(4);
    for (let i = 0; i < 1050; i++) gEval();
    console.log("eval:", beforeEval.toString(16), "->", savedEval.charCodeAt(4).toString(16));

    const gFn = new Function(`
        function g0() { return "\\u4231\\u5046\\u0001\\u0000AAAA"; }
        return g0;
    `)();
    const savedFn = gFn();
    const beforeFn = savedFn.charCodeAt(4);
    for (let i = 0; i < 1050; i++) gFn();
    console.log("function:", beforeFn.toString(16), "->", savedFn.charCodeAt(4).toString(16));
} else {
    console.log("eval:", "41", "->", "41");
    console.log("function:", "41", "->", "41");
}
