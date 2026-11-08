function mtAssert(value) { if (!value) throw new Error('mid-turn tier-up'); }
function mtFactory(seed) { return function mtClosure(n) { seed += n; return seed; }; }
function mtRecursive(n) { return n ? 1 + mtRecursive(n - 1) : 0; }
function mtThrow(n) { if (n) throw n; return 7; }
function mtPulse(n) { return n + 1; }
function* mtGenerator(n) { try { yield n; yield n + 1; } finally { mtFinalized++; } }
async function mtAsync(promise) { return (await promise) + 5; }
var mtFinalized = 0, mtResolve;
var mtOld = mtFactory(10);
var mtSavedGenerator = mtGenerator(30);
mtAssert(mtSavedGenerator.next().value === 30);
mtGenerator(40).next();
var mtSavedAsync = mtAsync(new Promise(function (resolve) { mtResolve = resolve; }));
mtAsync(Promise.resolve(1));
function mtActive() {
  // Native installation happens with this interpreter frame still live.
  var local = 42, sum = 0;
  for (var i = 0; i < 20000; i++) {
    sum += mtPulse(i);
    if (i % 1000 === 0) {
      mtAssert(mtRecursive(12) === 12);
      try { mtThrow(19); } catch (e) { mtAssert(e === 19); }
    }
  }
  mtAssert(local === 42 && sum === 200010000);
}
mtActive();
mtAssert(mtOld(1) === 11 && mtOld(2) === 13);
mtAssert(mtFactory(50)(4) === 54 && mtOld(0) === 13);
mtAssert(mtSavedGenerator.next().value === 31);
mtAssert(mtSavedGenerator.next().done && mtFinalized === 1);
var mtFreshGenerator = mtGenerator(70);
mtAssert(mtFreshGenerator.next().value === 70);
mtAssert(mtFreshGenerator.return(9).value === 9 && mtFinalized === 2);
mtAssert(mtThrow(0) === 7);
if (typeof $262 === 'object' && typeof $262.createRealm === 'function') {
  var mtOther = $262.createRealm().global;
  var mtOtherFunction = new mtOther.Function('return this;');
  for (var mtRealmIndex = 0; mtRealmIndex < 2000; mtRealmIndex++) {
    mtAssert(mtOtherFunction() === mtOther);
    mtAssert(mtOtherFunction.call(null) === mtOther);
  }
}
var mtEval = globalThis.eval;
if (typeof mtEval === 'function' && typeof Function === 'function') {
  mtAssert(mtEval('mtOld(3)') === 16);
  mtAssert(Function('return mtOld(4)')() === 20);
}
mtResolve(80);
mtSavedAsync.then(function (value) { mtAssert(value === 85); print('mid-turn tier-up ok'); });
