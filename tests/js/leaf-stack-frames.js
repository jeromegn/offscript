// Verify that budget-elided leaf functions preserve both their own frame and
// the caller's exact line:column in Error.stack across every way a leaf can
// throw or be observed on the stack.

function leafPropAdd(o) { return o.x + 1; }
function callerPropAdd(o) {
  var pad = 1;
  return leafPropAdd(o);
}

function leafPropSub(o) { return o.x - 1; }
function callerPropSub(o) {
  var pad = 1;
  return leafPropSub(o);
}

function leafBareProp(o) { return o.x; }
function callerBareProp(o) {
  var pad = 1;
  return leafBareProp(o);
}

function leafAddVal(a, b) { return a + b; }
function callerAddVal(a, b) {
  var pad = 1;
  return leafAddVal(a, b);
}

function leafAddOne(a) { return a + 1; }
function callerAddOne(a) {
  var pad = 1;
  return leafAddOne(a);
}

function leafMulti(o) { return o.x + 1; }
function callerMulti(o, branch) {
  if (branch) {
    return leafMulti(o);
  }
  return leafMulti(o);
}

function leafTdz() { return tdzLater; }
function callerTdz() {
  var pad = 1;
  return leafTdz();
}

function leafCapture(o) { return o.x + 1; }
function callerCapture(o) {
  var pad = 1;
  return leafCapture(o);
}

function leafRange(o) { return o.x + 1; }
function callerRange(o) {
  var pad = 1;
  return leafRange(o);
}

function pureEq(a, b) { return a === b; }
function callerPure(a, b) { return pureEq(a, b); }

function summarize(calleeName, callerName, stack) {
  var lines = String(stack).split("\n");
  var hasCallee = lines.some(function (l) {
    return l.indexOf("at " + calleeName + " ") !== -1;
  });
  var callerLine = lines.find(function (l) {
    return l.indexOf("at " + callerName + " ") !== -1;
  });
  var m = callerLine && /:(\d+:\d+)\)?$/.exec(callerLine);
  return "hasCallee=" + hasCallee + " callerLoc=" + (m ? m[1] : "MISSING");
}

function runThrow(calleeName, callerName, fn) {
  try {
    fn();
    return "NO_THROW";
  } catch (e) {
    return e.name + " " + summarize(calleeName, callerName, e.stack);
  }
}

// Warm all callers past tier-up threshold 2.
for (var i = 0; i < 6; i++) {
  callerPropAdd({ x: i });
  callerPropSub({ x: i });
  callerBareProp({ x: i });
  callerAddVal(i, 1);
  callerAddOne(i);
  callerMulti({ x: i }, i & 1);
  callerCapture({ x: i });
  callerRange({ x: i });
  callerPure(i, i);
}

var throwGetter = { get x() { throw new TypeError("getter_boom"); } };
var badValueOf = { valueOf: function () { throw new TypeError("valof_boom"); } };

var capturedStack = "";
var captureGetter = {
  get x() {
    capturedStack = new Error("cap").stack;
    return 1;
  }
};

console.log("propAdd_null:", runThrow("leafPropAdd", "callerPropAdd", function () { callerPropAdd(null); }));
console.log("propAdd_getter:", runThrow("leafPropAdd", "callerPropAdd", function () { callerPropAdd(throwGetter); }));
console.log("propSub_null:", runThrow("leafPropSub", "callerPropSub", function () { callerPropSub(null); }));
console.log("propSub_getter:", runThrow("leafPropSub", "callerPropSub", function () { callerPropSub(throwGetter); }));
console.log("bareProp_null:", runThrow("leafBareProp", "callerBareProp", function () { callerBareProp(null); }));
console.log("addVal_valueOf:", runThrow("leafAddVal", "callerAddVal", function () { callerAddVal(badValueOf, 1); }));
console.log("addOne_valueOf:", runThrow("leafAddOne", "callerAddOne", function () { callerAddOne(badValueOf); }));
console.log("multi_branch1:", runThrow("leafMulti", "callerMulti", function () { callerMulti(null, true); }));
console.log("multi_branch2:", runThrow("leafMulti", "callerMulti", function () { callerMulti(null, false); }));

// TDZ read before `let tdzLater` is initialized.
console.log("tdz:", runThrow("leafTdz", "callerTdz", function () { callerTdz(); }));
let tdzLater = 42;
if (callerTdz() !== 42) throw new Error("tdz after init failed");

// new Error().stack captured inside a getter triggered by the leaf.
callerCapture(captureGetter);
console.log("capture_getter:", summarize("leafCapture", "callerCapture", capturedStack));

// RangeError from call-depth limit reached inside a getter under the leaf:
// probe the depth cliff first, then step back a few frames so leafRange and
// callerRange stay within Error.stackTraceLimit regardless of max call depth.
function overflowInsideGetter() {
  return 1 + overflowInsideGetter(); // not a tail call: strict code has proper tail calls
}
var rangeGetter = {
  get x() {
    return overflowInsideGetter();
  }
};
var rangeResult = "MISSING";
function climbToCliff(depth) {
  try {
    return climbToCliff(depth + 1);
  } catch (e) {
    return depth;
  }
}
var cliff = climbToCliff(0);
function descendAndTrigger(remaining) {
  if (remaining > 0) return descendAndTrigger(remaining - 1);
  rangeResult = runThrow("leafRange", "callerRange", function () { callerRange(rangeGetter); });
}
descendAndTrigger(Math.max(0, cliff - 5));
console.log("range_getter:", rangeResult);
console.log("pure_eq:", callerPure(3, 3), callerPure(3, 4));
