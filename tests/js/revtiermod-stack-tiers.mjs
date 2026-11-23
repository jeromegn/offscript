// Reviewer reproducer (revtiermod): Error.stack text of a module function
// depends on the tier that ran it. The .stdout is what the eager unit prints
// (base 2d1a8d2b, and the branch with FERROSCRIPT_TIERED_MODULES=0 or without
// --tiered). With `run --tiered` (FERROSCRIPT_TIER_THRESHOLD=inf or 2,
// FERROSCRIPT_TIER_ASYNC=0) and with `run --lazy` the branch prints
//   - readLate: column 8 (the function) in tier 0 instead of the column of the
//     enclosing call, and at threshold 2 the column changes after promotion;
//   - writeImport: an extra `inner` frame in tier 0, which the eager unit and
//     promoted code do not record.
// Classic scripts already differ in the first way between tiers on the base.
import { readLate, writeImport } from "./revtiermod-stack-tiers/dep.mjs";
function show(f) {
    try { f(); return "no throw"; }
    catch (e) { return String(e.stack).split("\n").slice(0, 3).map((l) => l.trim().replace(/\(.*\//, "(")).join(" > "); }
}
const seen = [];
for (let i = 0; i < 6; i++) {
    for (const f of [readLate, writeImport]) {
        const line = f.name + " " + show(f);
        if (!seen.includes(line)) { seen.push(line); console.log(i, line); }
    }
}
export let late = 1;
