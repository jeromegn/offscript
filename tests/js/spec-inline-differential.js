// Differential test for guarded small-leaf inlining (src/spec_inline.rs).
// Crosses 50 leaf bodies across every operator and form the inliner accepts
// (arithmetic, comparisons, typeof, !, &&, ||, ?:, property reads, local
// assignments & re-assignments, dropped & comma expressions, closure reads,
// sloppy & strict `this`) against 18 operand kinds (small int, 0, double, -0,
// NaN, string, true, false, null, undefined, BigInt, counting valueOf,
// throwing valueOf, plain object, getter, throwing getter, array, function).
// Each direct caller is warmed so spec_inline triggers, then compared against
// a non-inlined try/finally oracle on result (Object.is), thrown error name &
// message, and side-effect counters, plus a full FNV-1a digest for
// FERROSCRIPT_SPEC_INLINE=1 vs FERROSCRIPT_SPEC_INLINE=0 verification.

var valueOfHits = 0;
var getterHits = 0;

var plainObj = { x: 4 };
var countObj = {
  x: 6,
  valueOf: function () { valueOfHits++; return 7; }
};
var throwObj = {
  x: 5,
  valueOf: function () { valueOfHits++; throw new Error("v_boom"); }
};
var getterObj = {
  get x() { getterHits++; return 11; }
};
var throwGetterObj = {
  get x() { getterHits++; throw new Error("g_boom"); }
};
var arrVal = [1, 2];
var fnVal = function sampleFn() { return 1; };

var ALL_OPERANDS = [
  3, 0, 2.5, -0, NaN, "hi", true, false, null, undefined, 2n,
  countObj, throwObj, plainObj, getterObj, throwGetterObj, arrVal, fnVal
];
// Representative partner indices covering every operand category:
// 3, -0, "hi", null, undefined, 2n, countObj, throwObj, plainObj, getterObj
var PARTNER_IDX = [0, 3, 5, 8, 9, 10, 11, 12, 13, 14];

var capNum = 10;
var capObj = { x: 20 };
let capMut = 30;

// --- 18 Unary / property / closure leaf bodies + direct callers + try/finally oracles ---
function u0_l(a) { return -a; }
function u0_c(a) { return u0_l(a); }
function u0_r(a) { try { return -a; } finally {} }

function u1_l(a) { return !a; }
function u1_c(a) { return u1_l(a); }
function u1_r(a) { try { return !a; } finally {} }

function u2_l(a) { return typeof a; }
function u2_c(a) { return u2_l(a); }
function u2_r(a) { try { return typeof a; } finally {} }

function u3_l(a) { return typeof a === "number"; }
function u3_c(a) { return u3_l(a); }
function u3_r(a) { try { return typeof a === "number"; } finally {} }

function u4_l(a) { return typeof (a + 1) === "number"; }
function u4_c(a) { return u4_l(a); }
function u4_r(a) { try { return typeof (a + 1) === "number"; } finally {} }

function u5_l(a) { return (a + 1) === undefined; }
function u5_c(a) { return u5_l(a); }
function u5_r(a) { try { return (a + 1) === undefined; } finally {} }

function u6_l(a) { return a.x; }
function u6_c(a) { return u6_l(a); }
function u6_r(a) { try { return a.x; } finally {} }

function u7_l(a) { return a.x + 1; }
function u7_c(a) { return u7_l(a); }
function u7_r(a) { try { return a.x + 1; } finally {} }

function u8_l(a) { return !a.x; }
function u8_c(a) { return u8_l(a); }
function u8_r(a) { try { return !a.x; } finally {} }

function u9_l(a) { return typeof a.x === "number"; }
function u9_c(a) { return u9_l(a); }
function u9_r(a) { try { return typeof a.x === "number"; } finally {} }

function u10_l(a) { return typeof (a.x + 1) === "number"; }
function u10_c(a) { return u10_l(a); }
function u10_r(a) { try { return typeof (a.x + 1) === "number"; } finally {} }

function u11_l(a) { return a.x === undefined; }
function u11_c(a) { return u11_l(a); }
function u11_r(a) { try { return a.x === undefined; } finally {} }

function u12_l(a) { return (a.x + 1) === undefined; }
function u12_c(a) { return u12_l(a); }
function u12_r(a) { try { return (a.x + 1) === undefined; } finally {} }

function u13_l(a) { a.x; return 42; }
function u13_c(a) { return u13_l(a); }
function u13_r(a) { try { a.x; return 42; } finally {} }

function u14_l(a) { var y = t; var t = a; return y; }
function u14_c(a) { return u14_l(a); }
function u14_r(a) { try { var y = t; var t = a; return y; } finally {} }

function u15_l(a) { return capNum + a; }
function u15_c(a) { return u15_l(a); }
function u15_r(a) { try { return capNum + a; } finally {} }

function u16_l(a) { return capObj.x + a; }
function u16_c(a) { return u16_l(a); }
function u16_r(a) { try { return capObj.x + a; } finally {} }

function u17_l(a) { return capMut + a; }
function u17_c(a) { return u17_l(a); }
function u17_r(a) { try { return capMut + a; } finally {} }

var UNARY = [
  ["neg", u0_c, u0_r, 3],
  ["not", u1_c, u1_r, 3],
  ["typeof_a", u2_c, u2_r, 3],
  ["typeof_num", u3_c, u3_r, 3],
  ["typeof_add_num", u4_c, u4_r, 3],
  ["undef_add", u5_c, u5_r, 3],
  ["prop_x", u6_c, u6_r, plainObj],
  ["prop_x_add1", u7_c, u7_r, plainObj],
  ["prop_x_not", u8_c, u8_r, plainObj],
  ["prop_x_typeof_num", u9_c, u9_r, plainObj],
  ["prop_x_add1_typeof_num", u10_c, u10_r, plainObj],
  ["prop_x_undef", u11_c, u11_r, plainObj],
  ["prop_x_add1_undef", u12_c, u12_r, plainObj],
  ["prop_drop_ret", u13_c, u13_r, plainObj],
  ["hoisted_var_read", u14_c, u14_r, 3],
  ["closure_num_add", u15_c, u15_r, 3],
  ["closure_obj_prop", u16_c, u16_r, 3],
  ["closure_mut_add", u17_c, u17_r, 3]
];

// --- 30 Binary / branching / local-alias / drop leaf bodies ---
function b0_l(a, b) { return a + b; }
function b0_c(a, b) { return b0_l(a, b); }
function b0_r(a, b) { try { return a + b; } finally {} }

function b1_l(a, b) { return a - b; }
function b1_c(a, b) { return b1_l(a, b); }
function b1_r(a, b) { try { return a - b; } finally {} }

function b2_l(a, b) { return a * b; }
function b2_c(a, b) { return b2_l(a, b); }
function b2_r(a, b) { try { return a * b; } finally {} }

function b3_l(a, b) { return a / b; }
function b3_c(a, b) { return b3_l(a, b); }
function b3_r(a, b) { try { return a / b; } finally {} }

function b4_l(a, b) { return a < b; }
function b4_c(a, b) { return b4_l(a, b); }
function b4_r(a, b) { try { return a < b; } finally {} }

function b5_l(a, b) { return a <= b; }
function b5_c(a, b) { return b5_l(a, b); }
function b5_r(a, b) { try { return a <= b; } finally {} }

function b6_l(a, b) { return a > b; }
function b6_c(a, b) { return b6_l(a, b); }
function b6_r(a, b) { try { return a > b; } finally {} }

function b7_l(a, b) { return a >= b; }
function b7_c(a, b) { return b7_l(a, b); }
function b7_r(a, b) { try { return a >= b; } finally {} }

function b8_l(a, b) { return a === b; }
function b8_c(a, b) { return b8_l(a, b); }
function b8_r(a, b) { try { return a === b; } finally {} }

function b9_l(a, b) { return a !== b; }
function b9_c(a, b) { return b9_l(a, b); }
function b9_r(a, b) { try { return a !== b; } finally {} }

function b10_l(a, b) { return a == b; }
function b10_c(a, b) { return b10_l(a, b); }
function b10_r(a, b) { try { return a == b; } finally {} }

function b11_l(a, b) { return a != b; }
function b11_c(a, b) { return b11_l(a, b); }
function b11_r(a, b) { try { return a != b; } finally {} }

function b12_l(a, b) { return a && b; }
function b12_c(a, b) { return b12_l(a, b); }
function b12_r(a, b) { try { return a && b; } finally {} }

function b13_l(a, b) { return a || b; }
function b13_c(a, b) { return b13_l(a, b); }
function b13_r(a, b) { try { return a || b; } finally {} }

function b14_l(a, b) { return a ? b : 9; }
function b14_c(a, b) { return b14_l(a, b); }
function b14_r(a, b) { try { return a ? b : 9; } finally {} }

function b15_l(a, b) { return a < b ? a : b; }
function b15_c(a, b) { return b15_l(a, b); }
function b15_r(a, b) { try { return a < b ? a : b; } finally {} }

function b16_l(a, b) { if (a < b) return a; return b; }
function b16_c(a, b) { return b16_l(a, b); }
function b16_r(a, b) { try { if (a < b) return a; return b; } finally {} }

function b17_l(a, b) { return !(a < b); }
function b17_c(a, b) { return b17_l(a, b); }
function b17_r(a, b) { try { return !(a < b); } finally {} }

function b18_l(a, b) { return (a < b) === undefined; }
function b18_c(a, b) { return b18_l(a, b); }
function b18_r(a, b) { try { return (a < b) === undefined; } finally {} }

function b19_l(a, b) { return typeof (a + b) === "number"; }
function b19_c(a, b) { return b19_l(a, b); }
function b19_r(a, b) { try { return typeof (a + b) === "number"; } finally {} }

function b20_l(a, b) { return a.x + b.x; }
function b20_c(a, b) { return b20_l(a, b); }
function b20_r(a, b) { try { return a.x + b.x; } finally {} }

function b21_l(a, b) { return a.x < b.x; }
function b21_c(a, b) { return b21_l(a, b); }
function b21_r(a, b) { try { return a.x < b.x; } finally {} }

function b22_l(a, b) { var t = a; var u = t; t = b; return u; }
function b22_c(a, b) { return b22_l(a, b); }
function b22_r(a, b) { try { var t = a; var u = t; t = b; return u; } finally {} }

function b23_l(a, b) { var t = a + b; var u = t; t = a - b; return u; }
function b23_c(a, b) { return b23_l(a, b); }
function b23_r(a, b) { try { var t = a + b; var u = t; t = a - b; return u; } finally {} }

function b24_l(a, b) { var t = a < b; var u = t; t = b < a; return u; }
function b24_c(a, b) { return b24_l(a, b); }
function b24_r(a, b) { try { var t = a < b; var u = t; t = b < a; return u; } finally {} }

function b25_l(a, b) { var t = a; var u = t; if (b) { t = b; } return u; }
function b25_c(a, b) { return b25_l(a, b); }
function b25_r(a, b) { try { var t = a; var u = t; if (b) { t = b; } return u; } finally {} }

function b26_l(a, b) { var t = a; t = t + b; return t; }
function b26_c(a, b) { return b26_l(a, b); }
function b26_r(a, b) { try { var t = a; t = t + b; return t; } finally {} }

function b27_l(a, b) { a + b; return b; }
function b27_c(a, b) { return b27_l(a, b); }
function b27_r(a, b) { try { a + b; return b; } finally {} }

function b28_l(a, b) { return (a + 1) + (b, 2); }
function b28_c(a, b) { return b28_l(a, b); }
function b28_r(a, b) { try { return (a + 1) + (b, 2); } finally {} }

function b29_l(a, b) { return (a.x, a + b); }
function b29_c(a, b) { return b29_l(a, b); }
function b29_r(a, b) { try { return (a.x, a + b); } finally {} }

var BINARY = [
  ["add", b0_c, b0_r, 3, 4],
  ["sub", b1_c, b1_r, 3, 4],
  ["mul", b2_c, b2_r, 3, 4],
  ["div", b3_c, b3_r, 3, 4],
  ["lt", b4_c, b4_r, 3, 4],
  ["le", b5_c, b5_r, 3, 4],
  ["gt", b6_c, b6_r, 3, 4],
  ["ge", b7_c, b7_r, 3, 4],
  ["seq", b8_c, b8_r, 3, 4],
  ["sne", b9_c, b9_r, 3, 4],
  ["eq", b10_c, b10_r, 3, 4],
  ["ne", b11_c, b11_r, 3, 4],
  ["and", b12_c, b12_r, 3, 4],
  ["or", b13_c, b13_r, 3, 4],
  ["ternary", b14_c, b14_r, 3, 4],
  ["min_branch", b15_c, b15_r, 3, 4],
  ["if_return", b16_c, b16_r, 3, 4],
  ["not_lt", b17_c, b17_r, 3, 4],
  ["undef_lt", b18_c, b18_r, 3, 4],
  ["typeof_add_ab", b19_c, b19_r, 3, 4],
  ["prop_add_prop", b20_c, b20_r, plainObj, plainObj],
  ["prop_lt_prop", b21_c, b21_r, plainObj, plainObj],
  ["alias_any", b22_c, b22_r, 3, 4],
  ["alias_num", b23_c, b23_r, 3, 4],
  ["alias_bool", b24_c, b24_r, 3, 4],
  ["alias_cond", b25_c, b25_r, 3, 4],
  ["reassign_acc", b26_c, b26_r, 3, 4],
  ["drop_add_stmt", b27_c, b27_r, 3, 4],
  ["drop_comma_add", b28_c, b28_r, 3, 4],
  ["drop_comma_prop", b29_c, b29_r, plainObj, 4]
];

// --- 2 Sloppy / strict method direct-call leaves ---
function m0_l(a) { return this.x + a; }
function m0_r(a) { try { return this.x + a; } finally {} }
var m0_holder = { x: 4, f: m0_l };
function m0_c(a) { return m0_holder.f(a); }

function m1_l(a) { "use strict"; return this.x + a; }
function m1_r(a) { "use strict"; try { return this.x + a; } finally {} }
var m1_holder = { x: 4, f: m1_l };
function m1_c(a) { return m1_holder.f(a); }

var METHODS = [
  ["sloppy_this_prop", m0_c, m0_r, m0_holder],
  ["strict_this_prop", m1_c, m1_r, m1_holder]
];

function runOne(fn, a, b, useTwo) {
  var v0 = valueOfHits;
  var g0 = getterHits;
  try {
    var res = useTwo ? fn(a, b) : fn(a);
    return { ok: true, val: res, dv: valueOfHits - v0, dg: getterHits - g0 };
  } catch (e) {
    return { ok: false, name: String(e.name), msg: String(e.message), dv: valueOfHits - v0, dg: getterHits - g0 };
  }
}

function sameOutcome(x, y) {
  if (x.ok !== y.ok || x.dv !== y.dv || x.dg !== y.dg) return false;
  if (x.ok) return Object.is(x.val, y.val);
  return x.name === y.name && x.msg === y.msg;
}

function describeVal(v) {
  if (v === null) return "null";
  if (v === undefined) return "undefined";
  if (typeof v === "number") return Object.is(v, -0) ? "-0" : String(v);
  if (typeof v === "bigint") return v.toString() + "n";
  if (typeof v === "string") return "s:" + v;
  if (typeof v === "boolean") return "b:" + v;
  if (typeof v === "function") return "fn";
  if (Array.isArray(v)) return "arr";
  return "obj:" + (v === plainObj ? "plain" : v === countObj ? "count" : v === throwObj ? "throw" : v === getterObj ? "getter" : v === throwGetterObj ? "tgetter" : "other");
}

function outcomeTag(o) {
  if (o.ok) return "OK|" + describeVal(o.val) + "|" + o.dv + "|" + o.dg;
  return "ERR|" + o.name + "|" + o.msg + "|" + o.dv + "|" + o.dg;
}

var hash = 2166136261 >>> 0;
function mixStr(s) {
  for (var i = 0; i < s.length; i++) {
    hash ^= s.charCodeAt(i);
    hash = Math.imul(hash, 16777619) >>> 0;
  }
}

var totalCases = 0;
var mismatches = [];

function checkCase(label, got, exp) {
  totalCases++;
  var tag = outcomeTag(got);
  mixStr(label + "=" + tag + ";");
  if (!sameOutcome(got, exp) && mismatches.length < 10) {
    mismatches.push(label + " got=" + tag + " exp=" + outcomeTag(exp));
  }
}

// 1. Unary / property / closure templates
for (var u = 0; u < UNARY.length; u++) {
  var uEntry = UNARY[u];
  for (var w = 0; w < 6; w++) uEntry[1](uEntry[3]);
  for (var ai = 0; ai < ALL_OPERANDS.length; ai++) {
    var a = ALL_OPERANDS[ai];
    checkCase(uEntry[0] + "[" + ai + "]", runOne(uEntry[1], a, undefined, false), runOne(uEntry[2], a, undefined, false));
  }
}

// Mutate captured `let` and re-check closure_mut_add
capMut = 100;
for (var ai2 = 0; ai2 < ALL_OPERANDS.length; ai2++) {
  var a2 = ALL_OPERANDS[ai2];
  checkCase("closure_mut_after[" + ai2 + "]", runOne(u17_c, a2, undefined, false), runOne(u17_r, a2, undefined, false));
}

// 2. Binary / branching / local-alias / drop templates
var pairs = [];
var seen = {};
for (var i = 0; i < ALL_OPERANDS.length; i++) {
  for (var pi = 0; pi < PARTNER_IDX.length; pi++) {
    var j = PARTNER_IDX[pi];
    var k1 = i + "," + j;
    if (!seen[k1]) { seen[k1] = true; pairs.push([i, j]); }
    var k2 = j + "," + i;
    if (!seen[k2]) { seen[k2] = true; pairs.push([j, i]); }
  }
}

for (var b = 0; b < BINARY.length; b++) {
  var bEntry = BINARY[b];
  for (var w2 = 0; w2 < 6; w2++) bEntry[1](bEntry[3], bEntry[4]);
  for (var p = 0; p < pairs.length; p++) {
    var li = pairs[p][0];
    var ri = pairs[p][1];
    checkCase(
      bEntry[0] + "[" + li + "," + ri + "]",
      runOne(bEntry[1], ALL_OPERANDS[li], ALL_OPERANDS[ri], true),
      runOne(bEntry[2], ALL_OPERANDS[li], ALL_OPERANDS[ri], true)
    );
  }
}

// 3. Method direct-call leaves (sloppy & strict)
for (var m = 0; m < METHODS.length; m++) {
  var mEntry = METHODS[m];
  for (var w3 = 0; w3 < 6; w3++) mEntry[1](3);
  for (var ai3 = 0; ai3 < ALL_OPERANDS.length; ai3++) {
    var arg = ALL_OPERANDS[ai3];
    var v0 = valueOfHits, g0 = getterHits, got;
    try { got = { ok: true, val: mEntry[1](arg), dv: valueOfHits - v0, dg: getterHits - g0 }; }
    catch (e) { got = { ok: false, name: String(e.name), msg: String(e.message), dv: valueOfHits - v0, dg: getterHits - g0 }; }
    var v1 = valueOfHits, g1 = getterHits, exp;
    try { exp = { ok: true, val: mEntry[2].call(mEntry[3], arg), dv: valueOfHits - v1, dg: getterHits - g1 }; }
    catch (e2) { exp = { ok: false, name: String(e2.name), msg: String(e2.message), dv: valueOfHits - v1, dg: getterHits - g1 }; }
    checkCase(mEntry[0] + "[" + ai3 + "]", got, exp);
  }
}

if (mismatches.length > 0) {
  for (var mi = 0; mi < mismatches.length; mi++) console.log("MISMATCH:", mismatches[mi]);
}
console.log("total=" + totalCases + " mismatches=" + mismatches.length + " hash=" + hash.toString(16));
