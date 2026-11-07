var genericActualCount = 0;
function actualCallback(value, index) {
    genericActualCount++;
    return index < 2 ? value > 10 : index === 2 && value < 10;
}
var extraActuals = function(a, b) { return Array.prototype.every.call(arguments, actualCallback); };
if (!extraActuals(11, 12, 9) || genericActualCount !== 3) throw new Error('generic extra actual count');
function reduceActualCallback(previous, current, index) {
    if (previous !== 1 || index !== 0) throw new Error('generic fewer initial value');
    return current;
}
var fewerActuals = function(a,b,c) {
    'use strict';
    return Array.prototype.reduceRight.call(arguments, reduceActualCallback);
};
if (fewerActuals(0,1) !== 0) throw new Error('generic fewer result');
