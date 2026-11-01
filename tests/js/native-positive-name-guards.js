var positiveGuardObject = { stablePositiveGuard: 17 };
function positiveGuardFirst() { return positiveGuardObject.stablePositiveGuard; }
function positiveGuardSecond() { return positiveGuardObject.stablePositiveGuard + 2; }
if (positiveGuardFirst() !== 17) throw new Error('first deferred binding');
for (var positiveGuardIndex = 0; positiveGuardIndex < 300; positiveGuardIndex++) {
    positiveGuardObject['positive-guard-runtime-' + positiveGuardIndex] = positiveGuardIndex;
}
var positiveGuardAlias = positiveGuardObject;
positiveGuardAlias.stablePositiveGuard = 23;
if (positiveGuardSecond() !== 25 || positiveGuardFirst() !== 23) throw new Error('mutable alias after table growth');
if (positiveGuardObject['positive-guard-runtime-299'] !== 299) throw new Error('runtime name growth');
print('native positive name guards ok');
