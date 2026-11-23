// Reproducer: leaf call-budget elision (1cc70bb3) shrinks small property-reading
// leaves below Wasmtime's inlining threshold in linked units (--link runtime and
// --module), causing 2-level Cranelift inlining (caller <- readPlusOne <-
// $fs_unit_split_at). Because stack_traces.rs only records one innermost inlined
// frame, `readPlusOne` disappears from Error.stack and `caller` loses its call
// site line:column (15:10 -> 12:1).

function readPlusOne(o) {
  return o.x + 1;
}

function caller(o) {
  var pad = 1;
  // Call site is on line 15, col 10:
  return readPlusOne(o);
}

var badGetter = {
  get x() {
    throw new TypeError("getter_boom");
  }
};

function summarize(fn) {
  try {
    fn();
    return "NO_THROW";
  } catch (e) {
    var lines = String(e.stack).split("\n");
    var hasCallee = lines.some(function (l) {
      return l.indexOf("at readPlusOne ") !== -1;
    });
    var callerLine = lines.find(function (l) {
      return l.indexOf("at caller ") !== -1;
    });
    var m = callerLine && /:(\d+:\d+)\)?$/.exec(callerLine);
    return "hasCallee=" + hasCallee + " callerLoc=" + (m ? m[1] : "MISSING");
  }
}

for (var i = 0; i < 6; i++) caller({ x: i });

console.log("null:", summarize(function () { caller(null); }));
console.log("getter:", summarize(function () { caller(badGetter); }));
