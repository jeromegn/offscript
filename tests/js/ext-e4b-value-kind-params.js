// Parameters that tier 0 only saw holding one non-numeric kind (objects,
// Arrays, functions, strings, Booleans, alone or with null/undefined) get
// kind-first truthiness and strict-equality tests after promotion. Every
// other value must keep exactly the generic result. Each warmed kind has
// its own copy of the helpers, so each copy gets its own feedback.

function truthy_object(v) { return v ? "T" : "F"; }
function not_object(v) { return !v; }
function notnot_object(v) { return !!v; }
function branch_object(v) { if (v) return 1; return 0; }
function negBranch_object(v) { if (!v) return 1; return 0; }
function andOr_object(v, w) { var x = v && 1, y = w || 2; return (x === 1 ? "A" : "a") + (y === 2 ? "O" : "o"); }
function eq_object(a, b) { return a === b; }
function ne_object(a, b) { return a !== b; }
function eqRight_object(a, b) { return b === a; }
function eqSelf_object(a) { return a === a; }
function loopTruthy_object(v, n) { var c = 0; for (var i = 0; i < n; i++) { if (v) c++; } return c; }
var family_object = { truthy: truthy_object, not: not_object, notnot: notnot_object, branch: branch_object, negBranch: negBranch_object, andOr: andOr_object, eq: eq_object, ne: ne_object, eqRight: eqRight_object, eqSelf: eqSelf_object, loopTruthy: loopTruthy_object };

function truthy_objectOrNull(v) { return v ? "T" : "F"; }
function not_objectOrNull(v) { return !v; }
function notnot_objectOrNull(v) { return !!v; }
function branch_objectOrNull(v) { if (v) return 1; return 0; }
function negBranch_objectOrNull(v) { if (!v) return 1; return 0; }
function andOr_objectOrNull(v, w) { var x = v && 1, y = w || 2; return (x === 1 ? "A" : "a") + (y === 2 ? "O" : "o"); }
function eq_objectOrNull(a, b) { return a === b; }
function ne_objectOrNull(a, b) { return a !== b; }
function eqRight_objectOrNull(a, b) { return b === a; }
function eqSelf_objectOrNull(a) { return a === a; }
function loopTruthy_objectOrNull(v, n) { var c = 0; for (var i = 0; i < n; i++) { if (v) c++; } return c; }
var family_objectOrNull = { truthy: truthy_objectOrNull, not: not_objectOrNull, notnot: notnot_objectOrNull, branch: branch_objectOrNull, negBranch: negBranch_objectOrNull, andOr: andOr_objectOrNull, eq: eq_objectOrNull, ne: ne_objectOrNull, eqRight: eqRight_objectOrNull, eqSelf: eqSelf_objectOrNull, loopTruthy: loopTruthy_objectOrNull };

function truthy_array(v) { return v ? "T" : "F"; }
function not_array(v) { return !v; }
function notnot_array(v) { return !!v; }
function branch_array(v) { if (v) return 1; return 0; }
function negBranch_array(v) { if (!v) return 1; return 0; }
function andOr_array(v, w) { var x = v && 1, y = w || 2; return (x === 1 ? "A" : "a") + (y === 2 ? "O" : "o"); }
function eq_array(a, b) { return a === b; }
function ne_array(a, b) { return a !== b; }
function eqRight_array(a, b) { return b === a; }
function eqSelf_array(a) { return a === a; }
function loopTruthy_array(v, n) { var c = 0; for (var i = 0; i < n; i++) { if (v) c++; } return c; }
var family_array = { truthy: truthy_array, not: not_array, notnot: notnot_array, branch: branch_array, negBranch: negBranch_array, andOr: andOr_array, eq: eq_array, ne: ne_array, eqRight: eqRight_array, eqSelf: eqSelf_array, loopTruthy: loopTruthy_array };

function truthy_arrayOrUndefined(v) { return v ? "T" : "F"; }
function not_arrayOrUndefined(v) { return !v; }
function notnot_arrayOrUndefined(v) { return !!v; }
function branch_arrayOrUndefined(v) { if (v) return 1; return 0; }
function negBranch_arrayOrUndefined(v) { if (!v) return 1; return 0; }
function andOr_arrayOrUndefined(v, w) { var x = v && 1, y = w || 2; return (x === 1 ? "A" : "a") + (y === 2 ? "O" : "o"); }
function eq_arrayOrUndefined(a, b) { return a === b; }
function ne_arrayOrUndefined(a, b) { return a !== b; }
function eqRight_arrayOrUndefined(a, b) { return b === a; }
function eqSelf_arrayOrUndefined(a) { return a === a; }
function loopTruthy_arrayOrUndefined(v, n) { var c = 0; for (var i = 0; i < n; i++) { if (v) c++; } return c; }
var family_arrayOrUndefined = { truthy: truthy_arrayOrUndefined, not: not_arrayOrUndefined, notnot: notnot_arrayOrUndefined, branch: branch_arrayOrUndefined, negBranch: negBranch_arrayOrUndefined, andOr: andOr_arrayOrUndefined, eq: eq_arrayOrUndefined, ne: ne_arrayOrUndefined, eqRight: eqRight_arrayOrUndefined, eqSelf: eqSelf_arrayOrUndefined, loopTruthy: loopTruthy_arrayOrUndefined };

function truthy_function(v) { return v ? "T" : "F"; }
function not_function(v) { return !v; }
function notnot_function(v) { return !!v; }
function branch_function(v) { if (v) return 1; return 0; }
function negBranch_function(v) { if (!v) return 1; return 0; }
function andOr_function(v, w) { var x = v && 1, y = w || 2; return (x === 1 ? "A" : "a") + (y === 2 ? "O" : "o"); }
function eq_function(a, b) { return a === b; }
function ne_function(a, b) { return a !== b; }
function eqRight_function(a, b) { return b === a; }
function eqSelf_function(a) { return a === a; }
function loopTruthy_function(v, n) { var c = 0; for (var i = 0; i < n; i++) { if (v) c++; } return c; }
var family_function = { truthy: truthy_function, not: not_function, notnot: notnot_function, branch: branch_function, negBranch: negBranch_function, andOr: andOr_function, eq: eq_function, ne: ne_function, eqRight: eqRight_function, eqSelf: eqSelf_function, loopTruthy: loopTruthy_function };

function truthy_string(v) { return v ? "T" : "F"; }
function not_string(v) { return !v; }
function notnot_string(v) { return !!v; }
function branch_string(v) { if (v) return 1; return 0; }
function negBranch_string(v) { if (!v) return 1; return 0; }
function andOr_string(v, w) { var x = v && 1, y = w || 2; return (x === 1 ? "A" : "a") + (y === 2 ? "O" : "o"); }
function eq_string(a, b) { return a === b; }
function ne_string(a, b) { return a !== b; }
function eqRight_string(a, b) { return b === a; }
function eqSelf_string(a) { return a === a; }
function loopTruthy_string(v, n) { var c = 0; for (var i = 0; i < n; i++) { if (v) c++; } return c; }
var family_string = { truthy: truthy_string, not: not_string, notnot: notnot_string, branch: branch_string, negBranch: negBranch_string, andOr: andOr_string, eq: eq_string, ne: ne_string, eqRight: eqRight_string, eqSelf: eqSelf_string, loopTruthy: loopTruthy_string };

function truthy_stringOrNull(v) { return v ? "T" : "F"; }
function not_stringOrNull(v) { return !v; }
function notnot_stringOrNull(v) { return !!v; }
function branch_stringOrNull(v) { if (v) return 1; return 0; }
function negBranch_stringOrNull(v) { if (!v) return 1; return 0; }
function andOr_stringOrNull(v, w) { var x = v && 1, y = w || 2; return (x === 1 ? "A" : "a") + (y === 2 ? "O" : "o"); }
function eq_stringOrNull(a, b) { return a === b; }
function ne_stringOrNull(a, b) { return a !== b; }
function eqRight_stringOrNull(a, b) { return b === a; }
function eqSelf_stringOrNull(a) { return a === a; }
function loopTruthy_stringOrNull(v, n) { var c = 0; for (var i = 0; i < n; i++) { if (v) c++; } return c; }
var family_stringOrNull = { truthy: truthy_stringOrNull, not: not_stringOrNull, notnot: notnot_stringOrNull, branch: branch_stringOrNull, negBranch: negBranch_stringOrNull, andOr: andOr_stringOrNull, eq: eq_stringOrNull, ne: ne_stringOrNull, eqRight: eqRight_stringOrNull, eqSelf: eqSelf_stringOrNull, loopTruthy: loopTruthy_stringOrNull };

function truthy_boolean(v) { return v ? "T" : "F"; }
function not_boolean(v) { return !v; }
function notnot_boolean(v) { return !!v; }
function branch_boolean(v) { if (v) return 1; return 0; }
function negBranch_boolean(v) { if (!v) return 1; return 0; }
function andOr_boolean(v, w) { var x = v && 1, y = w || 2; return (x === 1 ? "A" : "a") + (y === 2 ? "O" : "o"); }
function eq_boolean(a, b) { return a === b; }
function ne_boolean(a, b) { return a !== b; }
function eqRight_boolean(a, b) { return b === a; }
function eqSelf_boolean(a) { return a === a; }
function loopTruthy_boolean(v, n) { var c = 0; for (var i = 0; i < n; i++) { if (v) c++; } return c; }
var family_boolean = { truthy: truthy_boolean, not: not_boolean, notnot: notnot_boolean, branch: branch_boolean, negBranch: negBranch_boolean, andOr: andOr_boolean, eq: eq_boolean, ne: ne_boolean, eqRight: eqRight_boolean, eqSelf: eqSelf_boolean, loopTruthy: loopTruthy_boolean };

function truthy_mixed(v) { return v ? "T" : "F"; }
function not_mixed(v) { return !v; }
function notnot_mixed(v) { return !!v; }
function branch_mixed(v) { if (v) return 1; return 0; }
function negBranch_mixed(v) { if (!v) return 1; return 0; }
function andOr_mixed(v, w) { var x = v && 1, y = w || 2; return (x === 1 ? "A" : "a") + (y === 2 ? "O" : "o"); }
function eq_mixed(a, b) { return a === b; }
function ne_mixed(a, b) { return a !== b; }
function eqRight_mixed(a, b) { return b === a; }
function eqSelf_mixed(a) { return a === a; }
function loopTruthy_mixed(v, n) { var c = 0; for (var i = 0; i < n; i++) { if (v) c++; } return c; }
var family_mixed = { truthy: truthy_mixed, not: not_mixed, notnot: notnot_mixed, branch: branch_mixed, negBranch: negBranch_mixed, andOr: andOr_mixed, eq: eq_mixed, ne: ne_mixed, eqRight: eqRight_mixed, eqSelf: eqSelf_mixed, loopTruthy: loopTruthy_mixed };

var obj = { a: 1 }, other = { a: 1 }, arr = [1, 2], arr2 = [1, 2];
var fn = function () {}, fn2 = function () {};
var str = "abc", built = ["a", "b", "c"].join("");
var warmups = {
  object: [obj, other, new Float64Array(2), new Map()],
  objectOrNull: [obj, null, other, undefined],
  array: [arr, arr2, []],
  arrayOrUndefined: [arr, undefined, arr2],
  function: [fn, fn2, Math.max],
  string: [str, built, "x", ""],
  stringOrNull: [str, null, ""],
  boolean: [true, false],
};

var proxy = new Proxy({}, {});
var revoked = Proxy.revocable({}, {}); revoked.revoke();
var sym = Symbol("s");
var probes = [
  ["undefined", undefined], ["null", null], ["0", 0], ["-0", -0], ["1", 1], ["NaN", NaN],
  ["1.5", 1.5], ["2**40", 2 ** 40], ["''", ""], ["'abc'", "abc"], ["built", built], ["'0'", "0"],
  ["true", true], ["false", false], ["[]", []], ["arr", arr], ["{}", {}], ["obj", obj],
  ["fn", fn], ["proxy", proxy], ["revoked", revoked.proxy], ["symbol", sym], ["0n", 0n], ["1n", 1n],
  ["boxed false", new Boolean(false)], ["boxed ''", new String("")], ["typed", new Int8Array(0)],
  ["date", new Date(0)], ["regexp", /x/],
];

// Long enough for background promotion to land before the probes run.
function warmFamily(f, warm) {
  for (var r = 0; r < 20000; r++) {
    var v = warm[r % warm.length], w = warm[(r + 1) % warm.length];
    f.truthy(v); f.not(v); f.notnot(v); f.branch(v); f.negBranch(v); f.andOr(v, w);
    f.eq(v, w); f.ne(v, w); f.eqRight(v, w); f.eqSelf(v); f.loopTruthy(v, 3);
  }
}

function probe(f) {
  var lines = [];
  for (var [name, p] of probes) {
    var row = [
      f.truthy(p), f.not(p), f.notnot(p), f.branch(p), f.negBranch(p), f.andOr(p, p),
      f.eq(p, p), f.ne(p, p), f.eqRight(p, p), f.eqSelf(p), f.loopTruthy(p, 2),
      f.eq(p, obj), f.eq(obj, p), f.ne(p, arr), f.eqRight(fn, p), f.eq(p, true), f.eq(false, p),
      f.eq(p, built), f.eq("abc", p), f.eq(p, -0), f.eq(p, null), f.eq(undefined, p),
    ];
    lines.push(name + ": " + row.join(" "));
  }
  return lines.join("\n");
}

var families = {
  object: family_object, objectOrNull: family_objectOrNull, array: family_array,
  arrayOrUndefined: family_arrayOrUndefined, function: family_function, string: family_string,
  stringOrNull: family_stringOrNull, boolean: family_boolean,
};
for (var kind in warmups) {
  var f = families[kind];
  warmFamily(f, warmups[kind]);
  console.log("== " + kind);
  console.log(probe(f));
}

// The warmed kinds against each other, with distinct but equal-looking values.
var g = family_mixed;
for (var r = 0; r < 20000; r++) { g.eq(obj, other); g.eq(arr, arr2); g.ne(obj, obj); g.eqRight(fn, fn2); }
console.log("identity", g.eq(obj, obj), g.eq(obj, other), g.ne(obj, other), g.eqRight(fn, fn), g.eqRight(fn, fn2));
console.log("mixed", g.eq(obj, "[object Object]"), g.eq(arr, "1,2"), g.ne(arr, 1), g.eq(true, 1), g.eq(1, true));
console.log("strings", g.eq("abc", built), g.ne(built, "abc"), g.eq(NaN, NaN), g.eq(0, -0), g.eq(1n, 1n));
