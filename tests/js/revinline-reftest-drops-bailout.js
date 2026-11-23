// Reproducer: src/spec_inline.rs:944-949 discards deferred bailout ops in
// W::RefTest(NullRef) and W::RefTest(Ref("$Number", false)), silently returning
// false/true instead of executing coercion, getters, or throwing TypeError.

function isUndefAdd(a, b) { return (a + b) === undefined; }
function isUndefLt(a, b) { return (a < b) === undefined; }
function isUndefPropAdd(o) { return (o.x + 1) === undefined; }
function isNumAdd(a, b) { return typeof (a + b) === "number"; }
function isNumPropAdd(o) { return typeof (o.x + 1) === "number"; }

function callUndefAdd(a, b) { return isUndefAdd(a, b); }
function callUndefLt(a, b) { return isUndefLt(a, b); }
function callUndefPropAdd(o) { return isUndefPropAdd(o); }
function callNumAdd(a, b) { return isNumAdd(a, b); }
function callNumPropAdd(o) { return isNumPropAdd(o); }

function capture(fn) {
  try {
    return "OK:" + String(fn());
  } catch (e) {
    return "ERR:" + e.name + ":" + e.message;
  }
}

var bad = { valueOf: function () { throw new Error("boom"); } };
var getterHits = 0;
var withGetter = { get x() { getterHits++; return 5; } };
var big = 1n;

// Warm with ordinary numbers first (also triggers tier-up under --tiered).
for (var w = 0; w < 5; w++) {
  callUndefAdd(1, 2);
  callUndefLt(1, 2);
  callUndefPropAdd({ x: 1 });
  callNumAdd(1, 2);
  callNumPropAdd({ x: 1 });
}

console.log("isNumAdd(str):", capture(function () { return callNumAdd("hi", "there"); }));
console.log("isNumAdd(bad):", capture(function () { return callNumAdd(bad, 1); }));
console.log("isNumPropAdd(null):", capture(function () { return callNumPropAdd(null); }));
console.log("isUndefAdd(bad):", capture(function () { return callUndefAdd(bad, 1); }));
console.log("isUndefLt(bad):", capture(function () { return callUndefLt(bad, 1); }));
console.log("isUndefAdd(bigint):", capture(function () { return callUndefAdd(big, 1); }));
console.log("isUndefPropAdd(null):", capture(function () { return callUndefPropAdd(null); }));
console.log("isUndefPropAdd(getter):", capture(function () { return callUndefPropAdd(withGetter); }), "hits=" + getterHits);
