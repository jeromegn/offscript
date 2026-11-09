function branch(value) { if (value) return 1; return 0; }
function check(value, expected) {
    if (branch(value) !== expected || Number(Boolean(value)) !== expected || Number(!value) !== 1 - expected)
        throw new Error('truthiness ' + String(value));
}
var falsy = [undefined, null, false, 0, -0, NaN, '', 0n];
var truthy = [true, 1, -1, Number.MIN_VALUE, -Number.MIN_VALUE, Number.MAX_VALUE,
    -Number.MAX_VALUE, Infinity, -Infinity, '0', '\0', 1n, -1n,
    [], {}, function () {}, Symbol(), new Number(0), new Boolean(false), new String('')];
for (var i = 0; i < falsy.length; i++) check(falsy[i], 0);
for (var j = 0; j < truthy.length; j++) check(truthy[j], 1);
// Truthiness never coerces an object, including a proxy or primitive wrapper.
var calls = 0;
var object = { valueOf: function () { calls++; return 0; }, toString: function () { calls++; return ''; } };
check(object, 1);
check(new Proxy(object, { get: function () { calls++; throw new Error('proxy hook'); } }), 1);
if (calls !== 0) throw new Error('coercion');
// Both signs and different NaN payloads stay falsy.
var buffer = new ArrayBuffer(8);
var view = new DataView(buffer);
for (var sign = 0; sign < 2; sign++) {
    // Zero, subnormal boundaries, the largest finite value, infinity,
    // and signaling/quiet NaNs with low and high payload bits.
    var patterns = [
        [0, 0, 0], [0, 1, 1], [0x000fffff, 0xffffffff, 1],
        [0x00100000, 0, 1], [0x7fefffff, 0xffffffff, 1],
        [0x7ff00000, 0, 1], [0x7ff00000, 1, 0],
        [0x7ff80000, 0, 0], [0x7fffffff, 0xffffffff, 0]
    ];
    for (var k = 0; k < patterns.length; k++) {
        view.setUint32(0, patterns[k][0] + (sign ? 0x80000000 : 0));
        view.setUint32(4, patterns[k][1]);
        check(view.getFloat64(0), patterns[k][2]);
    }
}
print('runtime truthiness numbers ok');
