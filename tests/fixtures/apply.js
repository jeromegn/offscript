var checks = 0;
function eq(actual, expected) {
    checks++;
    if (actual !== expected) throw new Error('apply check ' + checks + ': ' + actual + ' != ' + expected);
}
function throws(body, name) {
    var caught = false;
    try { body(); } catch (error) { caught = true; eq(error.name, name); }
    eq(caught, true);
}
function count() { return arguments.length; }
function collect() {
    var result = [];
    for (var i = 0; i < arguments.length; i++) result.push(arguments[i]);
    return result;
}
eq(count.apply(null), 0); eq(count.apply(null, null), 0); eq(count.apply(null, undefined), 0);
eq(count.apply(null, {}), 0); eq(count.apply(null, { length: -1 }), 0);
eq(count.apply(null, { length: NaN }), 0); eq(count.apply(null, { length: -(1 / 0) }), 0);
eq(count.apply(null, { length: -0 }), 0); eq(count.apply(null, { length: 0.9 }), 0);
eq(count.apply(null, { length: '2.9' }), 2);
var values = collect.apply(null, [1, undefined, null, true, 'x']);
eq(values.length, 5); eq(values[0], 1); eq(values[1], undefined); eq(values[2], null); eq(values[3], true); eq(values[4], 'x');
function receiver(a, b) { eq(this.tag, 7); return a + b; }
eq(receiver.apply({ tag: 7 }, [3, 4]), 7);
function forward() { return receiver.apply({ tag: 7 }, arguments); }
eq(forward(8, 9), 17);

// Capture length once; coerce once; getters read left to right with the receiver.
var trace = '';
var source = {};
var lengthValue = { valueOf: function () { trace += 'V'; return 3.9; } };
Object.defineProperty(source, 'length', { get: function () { eq(this, source); trace += 'L'; return lengthValue; } });
Object.defineProperty(source, '0', { get: function () { eq(this, source); trace += '0'; source[1] = 20; return 10; } });
Object.defineProperty(source, '2', { get: function () { trace += '2'; return 30; } });
values = collect.apply(null, source);
eq(trace, 'LV02'); eq(values.join(), '10,20,30');
var primitiveHints = '';
var exoticLength = {};
exoticLength[Symbol.toPrimitive] = function (hint) { primitiveHints += hint; return 2; };
eq(count.apply(null, { length: exoticLength }), 2); eq(primitiveHints, 'number');
var changing = { length: 3, 1: 2, 2: 3 };
Object.defineProperty(changing, '0', { get: function () { changing.length = 1; delete changing[1]; return 1; } });
values = collect.apply(null, changing);
eq(values.length, 3); eq(values[0], 1); eq(values[1], undefined); eq(values[2], 3);

// apply must not read or invoke @@iterator, including an accessor that throws.
Object.defineProperty(source, Symbol.iterator, { get: function () { throw new Error('iterator read'); } });
eq(collect.apply(null, source).length, 3);
var dense = [4, 5];
Object.defineProperty(dense, Symbol.iterator, { get: function () { throw new Error('array iterator read'); } });
eq(collect.apply(null, dense).join(), '4,5');

// Own indexed descriptors, holes, inherited entries, and explicit undefined.
var sparse = [10, 20, 30]; delete sparse[1];
var inheritedReads = 0;
Object.defineProperty(Array.prototype, '1', { get: function () { eq(this, sparse); inheritedReads++; return 99; }, configurable: true });
function describe() { return arguments[0] + ',' + arguments[1] + ',' + arguments[2]; }
eq(describe.apply(null, sparse), '10,99,30'); eq(inheritedReads, 1);
Object.defineProperty(sparse, '1', { value: undefined, configurable: true });
eq(describe.apply(null, sparse), '10,undefined,30'); eq(inheritedReads, 1);
delete Array.prototype[1];
var array = [1, 2, 3];
Object.defineProperty(array, '0', { get: function () { array[1] = 40; return 30; }, configurable: true });
eq(collect.apply(null, array).join(), '30,40,3');
var shrinking = [1, 2, 3];
Object.defineProperty(shrinking, '0', { get: function () { shrinking.length = 1; return 5; } });
values = collect.apply(null, shrinking);
eq(values.length, 3); eq(values[0], 5); eq(values[1], undefined); eq(values[2], undefined);
var growing = [0, 1];
Object.defineProperty(growing, '0', { get: function () { growing.push(2); return 3; } });
values = collect.apply(null, growing); eq(values.join(), '3,1'); eq(growing.length, 3);
var inheritedArray = Object.create([5, 6]); inheritedArray.length = 2;
eq(collect.apply(null, inheritedArray).join(), '5,6');

// Read all arguments before calling, keep object identity, and support >32 keys.
var object = {};
function mutate(value) { value.changed = 1; return value; }
eq(mutate.apply(null, { length: 1, 0: object }), object); eq(object.changed, 1);
var many = { length: 40 };
for (var i = 0; i < 40; i++) many[i] = i;
values = collect.apply(null, many); eq(values.length, 40); eq(values[31], 31); eq(values[32], 32); eq(values[39], 39);
var calls = 0;
function invoked() { calls++; }
var failure = { length: 2, 1: 4 };
Object.defineProperty(failure, '0', { get: function () { throw new Error('stop'); } });
throws(function () { invoked.apply(null, failure); }, 'Error'); eq(calls, 0);
var lengthFailure = {};
Object.defineProperty(lengthFailure, 'length', { get: function () { throw new Error('bad length'); } });
throws(function () { invoked.apply(null, lengthFailure); }, 'Error'); eq(calls, 0);
var lengthReads = 0;
var badTargetList = {};
Object.defineProperty(badTargetList, 'length', { get: function () { lengthReads++; return 1; } });
var invalidTarget = { apply: count.apply };
throws(function () { invalidTarget.apply(null, badTargetList); }, 'TypeError'); eq(lengthReads, 0);
throws(function () { count.apply(null, 'abc'); }, 'TypeError');
throws(function () { count.apply(null, 3); }, 'TypeError');
throws(function () { count.apply(null, true); }, 'TypeError');
throws(function () { count.apply(null, Symbol('x')); }, 'TypeError');
throws(function () { count.apply(null, 1n); }, 'TypeError');
throws(function () { count.apply(null, { length: Symbol('x') }); }, 'TypeError');
throws(function () { count.apply(null, { length: 1n }); }, 'TypeError');
throws(function () { count.apply(null, { length: { valueOf: function () { return 1n; } } }); }, 'TypeError');
function overridden() { throw new Error('called wrong target'); }
overridden.apply = function () { return 42; };
eq(overridden.apply(null, {}), 42);
print('apply ok');
