// For loops restore the enclosing scope on every exit: through saved scopes
// when no branch leaves the loop, and through a protected region when a
// labelled break or continue does. Later declarations and closures must see
// the function's own environment.
function check(ok, label) { if (!ok) throw new Error(label); }

function labelledContinue() {
  function read() { return x; }
  outer: for (var i = 0; i < 3; i++) {
    for (var j = 0; j < 3; j++) { if (j === 1) continue outer; }
  }
  let x = 1; return read();
}
function labelledBreak() {
  function read() { return x; }
  done: { for (var i = 0; i < 3; i++) { { let inner = i; if (inner === 1) break done; } } }
  let x = 2; return read();
}
function continueFromNestedBlock() {
  function read() { return x; }
  var seen = 0;
  for (var i = 0; i < 4; i++) { { let inner = i; if (inner % 2) continue; } seen++; }
  let x = seen; return read();
}
function throwCaughtOutside() {
  function read() { return x; }
  try { for (var i = 0; i < 3; i++) { { let inner = i; if (inner === 2) throw inner; } } }
  catch (e) { check(e === 2, 'thrown value'); }
  let x = 3; return read();
}
function* generatorLoops() {
  for (var i = 0; i < 2; i++) { for (var j = 0; j < 2; j++) { if (j) continue; yield i; } }
  let x = 4; yield x;
}
function sum(n) { var total = 0; for (var i = 0; i < n; i++) total += i; return total; }

check(labelledContinue() === 1, 'labelled continue');
check(labelledBreak() === 2, 'labelled break');
check(continueFromNestedBlock() === 2, 'continue from a nested block');
check(throwCaughtOutside() === 3, 'exception caught outside the loop');
check([...generatorLoops()].join() === '0,1,4', 'generator loops');
check(sum(5) === 10, 'ordinary loop');
print('loop scope restoration ok');
