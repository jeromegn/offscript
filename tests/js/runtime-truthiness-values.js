function check(value, expected) {
    var branch = 0;
    if (value) branch = 1;
    if (branch !== (expected ? 1 : 0)) throw new Error('if');
    if (!!value !== expected || Boolean(value) !== expected) throw new Error('boolean');
    var token = {};
    if (!Object.is(value && token, expected ? token : value)) throw new Error('and');
    if (!Object.is(value || token, expected ? value : token)) throw new Error('or');
    var iterations = 0;
    while (value) { iterations++; break; }
    if (iterations !== branch) throw new Error('while');
    return branch;
}
var falsy = [undefined, null, false, 0, -0, NaN, '', 0n];
var truthy = [true, 1, -1, Number.MIN_VALUE, -Number.MIN_VALUE,
    Infinity, -Infinity, '0', 'false', ' ', 1n, -1n,
    {}, [], function () {}, Symbol('x'), new Boolean(false), new Number(0), new String('')];
var conversions = 0;
var object = {
    valueOf: function () { conversions++; throw new Error('valueOf'); },
    toString: function () { conversions++; throw new Error('toString'); }
};
object[Symbol.toPrimitive] = function () { conversions++; throw new Error('toPrimitive'); };
truthy.push(object);
for (var repeat = 0; repeat < 3; repeat++) {
    for (var i = 0; i < falsy.length; i++) check(falsy[i], false);
    for (var i = 0; i < truthy.length; i++) check(truthy[i], true);
}
if (conversions !== 0) throw new Error('truthiness coerced an object');
print('runtime truthiness values ok');
