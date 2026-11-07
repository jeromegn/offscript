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
// Exceed the shipping small-index table too. Mapped indices stay virtual
// until the first extra actual argument needs the ordinary property map.
var wideActualCount = 0, wideLast;
function wideActualCallback(value) { wideActualCount++; wideLast = value; return true; }
function wideActuals(p0,p1,p2,p3,p4,p5,p6,p7,p8,p9,p10,p11,p12,p13,p14,p15,p16,p17,p18,p19,p20,p21,p22,p23,p24,p25,p26,p27,p28,p29,p30,p31) {
    p0 = 99;
    if (!Array.prototype.every.call(arguments, wideActualCallback)) throw new Error('wide every');
    p1 = 77;
    if (arguments[1] !== 77) throw new Error('mapping after materialization');
}
wideActuals(0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31,32);
if (wideActualCount !== 33 || wideLast !== 32) throw new Error('wide actual count');
