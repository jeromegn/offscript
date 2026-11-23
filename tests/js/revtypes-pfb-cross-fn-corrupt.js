// Reproduces silent cross-function linear-memory corruption in default mode
// (no --tiered flag, no env vars) via eval().
// Calling 0-parameter g0() causes fs_tier0_record_params to read $pcount = 32
// from g0's string literal and overwrite 256 bytes past g0's record, corrupting
// the adjacent deferred function victim(x) so victim(5) returns undefined.

if (typeof globalThis.eval === "function") {
    const [g0, victim] = (0, eval)(`(function make() {
        function g0() { return "\\u4231\\u5046\\u0020\\u0000"; }
        function victim(x) { return x + 100; }
        return [g0, victim];
    })()`);
    g0();
    console.log("before:", victim(5));
    for (let i = 0; i < 1050; i++) g0(1, 2, 3, 4, 5, 6, 7, 8);
    console.log("after:", victim(5));
} else {
    console.log("before:", 105);
    console.log("after:", 105);
}
