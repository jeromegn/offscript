var smallPreparationValue = 3;
function smallPreparationFactory(step) {
    return function () { return smallPreparationValue += step; };
}
var smallPreparationFirst = smallPreparationFactory(2);
var smallPreparationSecond = smallPreparationFactory(7);
if (smallPreparationFirst === smallPreparationSecond) throw 'shared function';
if (smallPreparationFirst() !== 5 || smallPreparationSecond() !== 12) throw 'closure';
smallPreparationValue = 20;
if (smallPreparationFirst() !== 22) throw 'global mutation';
print('small preparation passed');
