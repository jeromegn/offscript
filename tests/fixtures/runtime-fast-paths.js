var checks = 0;
function eq(actual, expected) {
    checks++;
    if (actual !== expected) throw new Error('runtime check ' + checks + ': ' + actual + ' != ' + expected);
}
var poison = {};
poison[Symbol.toPrimitive] = function () { throw new Error('unexpected primitive conversion'); };
poison.valueOf = function () { throw new Error('unexpected valueOf'); };
poison.toString = function () { throw new Error('unexpected toString'); };
var values = [null, undefined, false, true, 0, -0, NaN, 1, '', 'null', Symbol('x'), 0n, {}, [], function () {}, poison];
for (var i = 0; i < values.length; i++) {
    var value = values[i], nullish = i < 2;
    eq(value == null, nullish); eq(null == value, nullish);
    eq(value == undefined, nullish); eq(undefined == value, nullish);
    eq(value != null, !nullish); eq(null != value, !nullish);
    eq(value != undefined, !nullish); eq(undefined != value, !nullish);
}
// Non-null comparisons must still perform primitive conversion in order.
var trace = '';
var primitive = { valueOf: function () { trace += 'v'; return 7; } };
eq(primitive == '7', true); eq(trace, 'v');
eq('7' == primitive, true); eq(trace, 'vv');
eq(false == 0, true); eq(true == '1', true);

var parent = { value: 10, read: function () { return this.value; } };
var child = Object.create(parent); child.value = 20;
var grandchild = Object.create(child); grandchild.value = 30;
eq(parent.read(), 10); eq(child.read(), 20); eq(grandchild.read(), 30);
child.read = function () { return this.value + 1; };
eq(child.read(), 21); eq(grandchild.read(), 31);
delete child.read;
eq(child.read(), 20); eq(grandchild.read(), 30);
parent.read = function () { return this.value + 2; };
eq(grandchild.read(), 32); eq(child.read(), 22); eq(parent.read(), 12);
var reads = 0;
Object.defineProperty(parent, 'computed', {
    get: function () { reads++; return this.value * 2; }, configurable: true
});
eq(child.computed, 40); eq(grandchild.computed, 60); eq(reads, 2);
Object.defineProperty(child, 'computed', { value: undefined, configurable: true });
eq(child.computed, undefined); eq(grandchild.computed, undefined); eq(reads, 2);
delete child.computed; eq(child.computed, 40); eq(reads, 3);
eq(grandchild.missing, undefined); parent.missing = 99; eq(grandchild.missing, 99);
var array = [];
eq(array.length, 0); array.push(1); eq(array.length, 1); array.pop(); eq(array.length, 0);
print('runtime paths ok');
