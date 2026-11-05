var bgOld, bgGeneratorOld, bgAsyncResolve, bgAsyncOld, bgAsyncValue = 0;
function bgAssert(value) { if (!value) throw new Error('background tier-up'); }
function bgFactory(seed) { return function bgClosure(n) { seed += n; return seed; }; }
function bgRecursive(n) { return n ? 1 + bgRecursive(n - 1) : 0; }
function bgThrows(n) { if (n) throw n; return 7; }
function bgPendingOnly(n) { return n * 2; }
function bgCall(callback) { return callback(); }
function* bgGenerator(seed) { try { yield seed; yield seed + 1; } finally { bgAsyncValue += 1; } }
async function bgAsync(promise) { return (await promise) + 5; }
function bgBefore() {
  bgOld = bgFactory(10);
  bgFactory(20);
  bgAssert(bgOld(1) === 11 && bgOld(2) === 13);
  bgAssert(bgRecursive(30) === 30);
  bgAssert(bgThrows(0) === 7);
  try { bgThrows(9); } catch (e) { bgAssert(e === 9); }
  bgCall(function () { return 1; }); bgCall(function () { return 2; });
  bgGeneratorOld = bgGenerator(30);
  bgAssert(bgGeneratorOld.next().value === 30);
  bgGenerator(40).next();
  bgAsyncOld = bgAsync(new Promise(function (resolve) { bgAsyncResolve = resolve; }));
  bgAsync(Promise.resolve(1));
  // Once pending, even deep recursion and many calls must keep interpreting.
  for (var i = 0; i < 100; i++) bgAssert(bgRecursive(5) === 5);
}
function bgAfter() {
  bgAssert(bgOld(3) === 16);
  var fresh = bgFactory(50);
  bgAssert(fresh(4) === 54 && bgOld(0) === 16);
  bgAssert(bgRecursive(20) === 20);
  try { bgThrows(11); } catch (e) { bgAssert(e === 11); }
  try { bgCall(function () { throw 19; }); } catch (e) { bgAssert(e === 19); }
  bgAssert(bgGeneratorOld.next().value === 31);
  bgAssert(bgGeneratorOld.next().done && bgAsyncValue === 1);
  var freshGenerator = bgGenerator(70);
  bgAssert(freshGenerator.next().value === 70);
  bgAssert(freshGenerator.return(9).value === 9);
  bgAsyncResolve(80);
  bgAsyncOld.then(function (value) { bgAssert(value === 85); });
  bgAsync(Promise.resolve(90)).then(function (value) { bgAssert(value === 95); print('background tier-up ok'); });
}
if (typeof __bgHarness === 'undefined') { bgBefore(); bgAfter(); }
