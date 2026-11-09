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
    view.setUint32(0, sign ? 0xfff00000 : 0x7ff00000);
    view.setUint32(4, 1);
    check(view.getFloat64(0), 0);
}
print('runtime truthiness numbers ok');
