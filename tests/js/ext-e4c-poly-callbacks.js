// Two callbacks through one call site, then a third target, a rebinding, a
// non-callable value and fresh closures after the site has tiered up.
// Run interpreted, at low tier-up thresholds and natively.
function pcAssert(value, label) { if (!value) throw new Error(label); }
function pcInc(x) { return x + 1; }
function pcDbl(x) { return x * 2; }
function pcNeg(x) { return -x; }
function pcApply(f, x) { return f(x); }
function pcEach(list, f) { var s = 0; for (var i = 0; i < list.length; i++) s += f(list[i]); return s; }
function pcTwo(f, a, b) { return f(a, b); }
function pcAdd(a, b) { return a + b; }
function pcCat(a, b) { return String(a) + ':' + String(b); }
var pcData = []; for (var i = 0; i < 32; i++) pcData.push(i);
var pcTotal = 0;
for (var r = 0; r < 4000; r++) {
  pcTotal += pcApply((r & 1) ? pcInc : pcDbl, r);
  if ((r & 31) === 0) pcTotal += pcEach(pcData, (r & 32) ? pcInc : pcDbl);
}
pcAssert(pcTotal === 12093232, 'two callbacks ' + pcTotal);
var pcMixed = '';
for (var r = 0; r < 3000; r++) {
  var v = pcTwo((r & 1) ? pcAdd : pcCat, r, 1);
  if (r >= 2996) pcMixed += v + ',';
}
console.log('mixed results', pcMixed);
// A third target after tier-up takes the generic call.
var pcThird = 0;
for (var r = 0; r < 3000; r++) pcThird += pcApply(r % 3 === 0 ? pcNeg : (r & 1) ? pcInc : pcDbl, r);
console.log('third target', pcThird, pcApply(pcNeg, 5), pcEach([1, 2, 3], pcNeg));
// Closures of one code share feedback; each call uses its own scope.
function pcAdder(k) { return function (x) { return x + k; }; }
var pcA = pcAdder(100), pcB = pcAdder(1000), pcClosures = 0;
for (var r = 0; r < 3000; r++) pcClosures += pcApply((r & 1) ? pcA : pcB, 1);
console.log('closures', pcClosures, pcApply(pcAdder(7), 1));
// Bound functions, arrows and built-ins fall back to the ordinary call.
var pcBound = pcInc.bind(null), pcArrow = x => x - 7;
console.log('others', pcApply(pcBound, 1), pcApply(pcArrow, 1), pcApply(Math.abs, -3), pcApply(String, 12));
// A non-callable value throws the same TypeError after tier-up.
var pcCaught = 0, pcMessageOk = true;
for (var r = 0; r < 200; r++) {
  try { pcApply((r & 1) ? pcInc : (r % 4 === 0 ? 42 : undefined), r); }
  catch (e) { if (e instanceof TypeError) pcCaught++; else pcMessageOk = false; }
}
console.log('non-callable', pcCaught, pcMessageOk);
// Rebinding a target name does not keep calling the old function.
var pcSlot = { f: pcInc };
function pcViaSlot(x) { return pcSlot.f(x); }
for (var r = 0; r < 3000; r++) { pcSlot.f = (r & 1) ? pcInc : pcDbl; pcViaSlot(r); }
pcSlot.f = pcNeg;
console.log('rebound', pcViaSlot(9));
// Exceptions thrown by either direct target propagate with their own values.
function pcThrowA(x) { if (x === 1001) throw new RangeError('a' + x); return x; }
function pcThrowB(x) { if (x === 1002) throw new SyntaxError('b' + x); return -x; }
var pcThrown = [];
for (var r = 0; r < 1200; r++) {
  try { pcApply((r & 1) ? pcThrowA : pcThrowB, r); } catch (e) { pcThrown.push(e.name + ':' + e.message); }
}
console.log('thrown', pcThrown.join(' '));
// Recursion through a bimorphic site keeps its depth limit.
function pcDeepA(n) { return n === 0 ? 0 : 1 + pcApply((n & 1) ? pcDeepB : pcDeepA, n - 1); }
function pcDeepB(n) { return n === 0 ? 0 : 1 + pcApply((n & 1) ? pcDeepB : pcDeepA, n - 1); }
for (var r = 0; r < 300; r++) pcDeepA(20);
var pcOverflow = false;
try { pcDeepA(1e6); } catch (e) { pcOverflow = e instanceof RangeError; }
console.log('recursion', pcDeepA(200), pcOverflow);
