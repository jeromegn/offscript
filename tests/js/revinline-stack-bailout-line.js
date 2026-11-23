// Reproducer: in whole-module compilation (--link whole), spec_inline bails out
// to `$fs_call_scalar` (inlined by Cranelift) instead of a direct call to the
// scalar body, causing `Error.stack` to lose the caller's call-site line:column
// (`15:10`) and fall back to the function declaration header (`10:1`).

function add2(a, b) {
  return a + b;
}

function caller(a, b) {
  var x = 1;
  var y = 2;
  var z = 3;
  // Call site is on line 15, col 10 (after `return `):
  return add2(a, b);
}

var bad = {
  valueOf: function myValueOf() {
    throw new Error("boom");
  }
};

function test() {
  var sum = 0;
  for (var i = 0; i < 5; i++) sum += caller(i, 1);
  var fn = caller;
  try {
    fn(bad, 1);
  } catch (e) {
    var line = String(e.stack).split("\n").find(function (l) {
      return l.indexOf("at caller ") !== -1;
    });
    var m = line && /:(\d+:\d+)\)?$/.exec(line);
    console.log("caller loc:", m ? m[1] : "MISSING");
  }
}
test();
