// Reproduces forged parameter feedback in param_feedback::snapshot() even at
// FERROSCRIPT_TIER_THRESHOLD=2 (where fs_tier0_feedback_window never opens):
// snapshot() checks only word(data, at) == Some(MAGIC) without verifying
// parameters > 0, so a 0-parameter deferred function whose trailing string
// begins with "PFB1" injects a synthetic ParamKind record into LazyRequest
// and TierUpHistory (observable with FERROSCRIPT_PARAM_FEEDBACK_STATS=1
// FERROSCRIPT_TIER_THRESHOLD=2 FERROSCRIPT_TIER_ASYNC=1: recorded=1).

function make() {
    function g0() { return "\u4231\u5046\u0001\u0000\u0001\u0000\u0000\u0000"; }
    return g0;
}
const g0 = make();
let last = "";
for (let i = 0; i < 2000; i++) last = g0();
console.log("len:", last.length, "c4:", last.charCodeAt(4));
