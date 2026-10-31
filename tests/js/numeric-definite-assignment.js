// Definite assignment through if/else, conditional expressions, blocks and loops.
function onlyThen(c) { var x; if (c) x = 1.5; return x; }
function both(c) { var x; if (c) x = 1.5; else x = 2.5; return x * 2; }
function cond(n) { var r = n < 2 ? n * 1.5 : n / 3; return r + 0.25; }
function nested(a, b) { var x; if (a) { if (b) x = 1; else x = 2; } else x = 3; return x + 0.5; }
function partial(a, b) { var x; if (a) { if (b) x = 1; } else x = 3; return x + 0.5; }
function labeled(c) { var x; l: { if (c) break l; x = 4.5; } return x; }
function labeled2(c) { var x; l: { if (c) { x = 1.25; break l; } x = 4.5; } return x * 2; }
function loopBreak(n) { var y; for (var i = 0; ; i++) { if (i * 1.5 > n) { y = i * 0.5; break; } } return y + 1; }
function loopMaybe(n) { var y; for (var i = 0; i < n; i++) { y = i * 0.5; } return y; }
function whileTrue(n) { var y; while (true) { y = n * 0.5; if (y > 1) break; n = n + 1; } return y; }
function throwsArm(c) { var x; if (c) x = 2.5; else throw new Error("no"); return x * 2; }
function returnsArm(c) { var x; if (c) return -1; else x = 2.5; return x * 2; }
function sw(k) { var x; switch (k) { case 1: x = 1.5; break; case 2: x = 2.5; break; default: x = 3.5; } return x * 2; }
function sw2(k) { var x; switch (k) { case 1: x = 1.5; break; case 2: x = 2.5; } return x; }
function tryAssign(c) { var x; try { if (c) throw 1; x = 1.5; } catch (e) { x = 2.5; } return x * 2; }
function tryMaybe(c) { var x; try { if (c) throw 1; x = 1.5; } catch (e) { } return x; }
function condChain(n) { var t = 0; for (var i = 0; i < n; i++) t += (i & 1 ? i * 0.5 : -i * 0.25); return t; }
function logical(a, b) { var x; (a && (x = 1.5)) || (x = 2.5); return x * 2; }
function logical2(a) { var x; a && (x = 1.5); return x; }
var out = [];
for (var c of [true, false]) {
  out.push(onlyThen(c), both(c), nested(c, true), nested(c, false), partial(c, true), partial(c, false),
    labeled(c), labeled2(c), returnsArm(c), tryAssign(c), tryMaybe(c), logical(c, 1), logical2(c));
  try { out.push(throwsArm(c)); } catch (e) { out.push(e.message); }
}
out.push(cond(1), cond(5), loopBreak(4), loopMaybe(0), loopMaybe(3), whileTrue(0), whileTrue(3),
  sw(1), sw(2), sw(3), sw2(1), sw2(3), condChain(10), condChain(1001));
print(out.join(" "));
