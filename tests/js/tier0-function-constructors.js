// Function exists in whole-module runs but construction needs the dynamic compiler.
var dynamicConstruction = false;
try { dynamicConstruction = Function('return true')(); } catch (_) {}
if (dynamicConstruction) {
function constructorCheck(value, expected, label) {
    if (value !== expected) throw Error(label + ': ' + value);
}
var constructorGlobal = 5;
function makeDynamic() {
    var constructorGlobal = 100;
    return Function('x', 'return x + constructorGlobal');
}
var dynamicFunction = makeDynamic();
var expectedSource = 'function anonymous(x\n) {\nreturn x + constructorGlobal\n}';
constructorCheck(dynamicFunction.toString(), expectedSource, 'source before promotion');
constructorCheck(dynamicFunction.name, 'anonymous', 'name');
constructorCheck(dynamicFunction.length, 1, 'length');
for (var i = 0; i < 4; i++) constructorCheck(dynamicFunction(i), i + 5, 'global scope');
constructorCheck(dynamicFunction.toString(), expectedSource, 'source after promotion');
var destructured = Function('{a}', 'b = 3', '...rest', 'return a + b + rest.length');
for (var j = 0; j < 4; j++) constructorCheck(destructured({a: 2}, undefined, 4, 5), 7, 'parameters');
var duplicate = Function('x', 'x', 'return x');
constructorCheck(duplicate(1, 2), 2, 'sloppy duplicate');
for (var bad of [function () { Function('x)', 'return 1'); }, function () { Function('x', '"use strict"; var eval'); }]) {
    var caught = false;
    try { bad(); } catch (error) { caught = error instanceof SyntaxError; }
    constructorCheck(caught, true, 'independent parsing');
}
var GeneratorFunction = (function* () {}).constructor;
var generator = GeneratorFunction('x', 'yield x; return x + 1');
for (var k = 0; k < 4; k++) {
    var iterator = generator(7);
    constructorCheck(iterator.next().value, 7, 'generator yield');
    constructorCheck(iterator.next().value, 8, 'generator return');
}
}
print('tier0 function constructors ok');
