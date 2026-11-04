function independentAddressCheck(actual, expected, label) {
    if (actual !== expected) throw Error(label + ': ' + actual + ' !== ' + expected);
}
var independentPatternObject = {independentDestructureKey: 19, independentOtherKey: 23};
var {independentDestructureKey: independentFirstKey, ...independentObjectRest} = independentPatternObject;
independentAddressCheck(independentFirstKey, 19, 'object binding');
independentAddressCheck(independentObjectRest.independentOtherKey, 23, 'object rest binding');
var independentAssignedKey, independentAssignedRest;
({independentDestructureKey: independentAssignedKey, ...independentAssignedRest} = independentPatternObject);
independentAddressCheck(independentAssignedKey, 19, 'object assignment');
independentAddressCheck(independentAssignedRest.independentOtherKey, 23, 'object rest assignment');
var [independentArrayKey, ...independentArrayRest] = [29, 31, 37];
independentAddressCheck(independentArrayKey, 29, 'array binding');
independentAddressCheck(independentArrayRest.join(','), '31,37', 'array rest binding');
var independentArrayAssigned, independentArrayAssignedRest;
[independentArrayAssigned, ...independentArrayAssignedRest] = [41, 43, 47];
independentAddressCheck(independentArrayAssigned, 41, 'array assignment');
independentAddressCheck(independentArrayAssignedRest.join(','), '43,47', 'array rest assignment');
function independentLoopNames() {
    var independentLoopVar, independentLoopExisting, result = '';
    for (independentLoopExisting in {independentLoopProperty: 1}) result += independentLoopExisting;
    for (var independentLoopVar in {independentLoopProperty: 1}) result += independentLoopVar;
    for (let independentLoopLet in {independentLoopProperty: 1}) result += independentLoopLet;
    for (const independentLoopConst in {independentLoopProperty: 1}) result += independentLoopConst;
    independentAddressCheck(result, 'independentLoopProperty'.repeat(4), 'for-in names');
    result = 0;
    for (independentLoopExisting of [2]) result += independentLoopExisting;
    for (var independentLoopVar of [3]) result += independentLoopVar;
    for (let independentLoopLet of [5]) result += independentLoopLet;
    for (const independentLoopConst of [7]) result += independentLoopConst;
    independentAddressCheck(result, 17, 'for-of names');
}
independentLoopNames();
independentAddressCheck(`independent template ${53} suffix`, 'independent template 53 suffix', 'template text');
class IndependentSuperBase {
    set independentSuperProperty(value) { this.saved = value; }
}
class IndependentSuperDerived extends IndependentSuperBase {
    constructor() { super(); super.independentSuperProperty = 59; }
}
independentAddressCheck(new IndependentSuperDerived().saved, 59, 'derived super write');
print('independent addresses passed');
