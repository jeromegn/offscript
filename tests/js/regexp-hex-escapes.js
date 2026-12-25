// The small class and anchored-prefix filters have to advance over every
// digit of an escape, including either endpoint of a range.
function check(x) {
    if (!x) throw new Error("regexp hex escape");
}
const s = String.fromCharCode(65, 0, 68, 127, 128, 300);
for (let n = 0; n < 5; n++) {
    check(s.replace(/[\x00-\u001f\u007f]/g, "_") === "A_D_\x80\u012c");
    check(s.replace(/[^\x00-\x7f]/g, "_") === "A\0D\x7f__");
    check(s.search(/[\u0042-\x45]/) === 2);
    check("abc-]".replace(/[\x2d\u005D]/g, "!") === "abc!!");
    check("xg4".replace(/[\xg4]/g, "-") === "---");
    check("\u0080".replace(/[\x80]/g, "a") === "a");
    check(/^(?:\x41\u0042|\x2e[\x41-\u005A])/.test(".D"));
    check(!/^(?:\x41\u0042|\x2e[\x41-\u005A])/.test(".d"));
    check(/^\x41\u0042/.test("AB"));
    check(/[\x41-\x5a]/iu.test("\u212a"));
    // All matching methods should use the same case folding.
    for (const c of ["K", "s", "\u017f", "\u212a"]) {
        const re = /[\x41-\x5a]/i;
        check(re.test(c) === (re.exec(c) !== null));
    }
}
