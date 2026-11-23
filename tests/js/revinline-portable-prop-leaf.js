// Reproducer: src/spec_inline.rs:854-866 matches W::GlobalGet before
// `w if w.data_identity().is_some()`, making line 866 unreachable dead code.
// In tier-up portable checks (FERROSCRIPT_TIER_THRESHOLD=2 page_host_js_corpus),
// fixed-address compilation inlines `getX` while portable compilation
// (`GlobalGet("$fs_unit_data_N")`) fails to inline it, breaking portability.

function getX(o) {
  return o.x;
}

function readX(o) {
  return getX(o);
}

var obj = { x: 7, y: 8 };
var total = 0;
for (var k = 0; k < 10; k++) total += readX(obj);
console.log(total);
