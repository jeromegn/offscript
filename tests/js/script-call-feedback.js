// The page-host test trains this source in fresh Stores, then runs its
// independently placed precompile after rebinding the profiled callees.
var callFeedbackMode = globalThis.callFeedbackMode || 0;
var callFeedbackUnicode = "é😀";

function callFeedbackAdd(a, b) { return a + b; }
function callFeedbackSubtract(a, b) { return a - b; }
function callFeedbackThrow(value) {
  if (value === null) throw new Error("direct throw");
  return value + 1;
}

function callFeedbackCallback(fn, x) {
  var result = fn(x, 1);
  return result;
}
function callFeedbackMethod(obj, x) {
  var result = obj.run(x, 1);
  return result;
}
function callFeedbackStored(obj, x) {
  var fn = obj.fn;
  var result = fn(x, 1);
  return result;
}
function callFeedbackDirect(fn, x) {
  var result = fn(x);
  return result;
}

var callFeedbackTarget = callFeedbackMode ? callFeedbackSubtract : callFeedbackAdd;
var callFeedbackHolder = {};
callFeedbackHolder.run = callFeedbackTarget;
var callFeedbackBox = { fn: callFeedbackTarget };
var callFeedbackExpected = callFeedbackMode ? 6 : 8;

for (var callFeedbackI = 0; callFeedbackI < 40; callFeedbackI++) {
  if (callFeedbackCallback(callFeedbackTarget, 7) !== callFeedbackExpected ||
      callFeedbackMethod(callFeedbackHolder, 7) !== callFeedbackExpected ||
      callFeedbackStored(callFeedbackBox, 7) !== callFeedbackExpected ||
      callFeedbackDirect(callFeedbackThrow, 7) !== 8) {
    throw new Error("wrong call target");
  }
}

function callFeedbackCheckStack(run, message, callee, caller) {
  try {
    run();
  } catch (error) {
    if (error.message === message &&
        String(error.stack).includes("at " + callee + " ") &&
        String(error.stack).includes("at " + caller + " ")) return;
    throw error;
  }
  throw new Error("expected " + message);
}
callFeedbackCheckStack(function () { callFeedbackDirect(callFeedbackThrow, null); },
  "direct throw", "callFeedbackThrow", "callFeedbackDirect");

if (callFeedbackMode === 2) {
  var callFeedbackBad = { valueOf: function () { throw new Error("inline bailout"); } };
  callFeedbackCheckStack(function () { callFeedbackCallback(callFeedbackAdd, callFeedbackBad); },
    "inline bailout", "callFeedbackAdd", "callFeedbackCallback");

  var callFeedbackEffects = "";
  Object.defineProperty(callFeedbackHolder, "run", {
    get: function () { callFeedbackEffects += "get "; return callFeedbackSubtract; }
  });
  var callFeedbackProxy = new Proxy(callFeedbackBox, {
    get: function (object, key) { callFeedbackEffects += key; return object[key]; }
  });
  var callFeedbackCallable = new Proxy(callFeedbackSubtract, {
    apply: function (target, receiver, args) {
      callFeedbackEffects += " apply";
      return Reflect.apply(target, receiver, args);
    }
  });
  if (callFeedbackMethod(callFeedbackHolder, 7) !== 6 ||
      callFeedbackStored(callFeedbackProxy, 7) !== 6 ||
      callFeedbackCallback(callFeedbackCallable, 7) !== 6 ||
      callFeedbackEffects !== "get fn apply") throw new Error("getter/proxy call");
}
