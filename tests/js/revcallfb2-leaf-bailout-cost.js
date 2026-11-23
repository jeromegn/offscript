// Second reviewer reproducer (revcallfb2): no feedback involved. A small leaf
// that is inlined with a number fast path and called with a string leaves the
// inlined code on every call. Count user instructions of the CLI on the base
// and on the branch (perf stat -e instructions:u ferroscript run THIS).
function add(a, b) { return a + b; }
function run(n) { var s = ""; var k = 0; for (var i = 0; i < n; i++) { s = add("a", i); k += s.length; } return k; }
console.log(run(1000000));
