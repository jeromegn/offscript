// Reproducer: src/spec_inline.rs:743-771 aliases a single-write local `b`
// directly to the mutable scratch slot of `a` (`$fs_inl_r0` / `$fs_inl_f0`),
// so a subsequent write to `a` overwrites `b`.

function aliasAny(x, y) {
  var a = x;
  var b = a;
  var a = y;
  return b;
}

function aliasBool(x, y) {
  var a = x < y;
  var b = a;
  var a = y < x;
  return b;
}

function aliasCond(x, y, c) {
  var a = x;
  var b = a;
  if (c) { var a = y; }
  return b;
}

function callAny(x, y) { return aliasAny(x, y); }
function callBool(x, y) { return aliasBool(x, y); }
function callCond(x, y, c) { return aliasCond(x, y, c); }

// Warm to also trigger tier-up under --tiered.
for (var w = 0; w < 5; w++) {
  callAny(1, 2);
  callBool(1, 2);
  callCond(1, 2, 0);
}

console.log("aliasAny:", callAny(1, 999));
console.log("aliasBool:", callBool(1, 9));
console.log("aliasCond(true):", callCond(1, 999, 1));
console.log("aliasCond(false):", callCond(1, 999, 0));
