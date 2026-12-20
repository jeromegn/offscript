// Leave the value boxed while forcing a numeric key.
function put(a, i, v) { return a[+i] = v; }
function check(a, b, label) {
    if (!Object.is(a, b)) throw new Error(label + ': ' + String(a));
}
var object = {}, symbol = Symbol('stored');
var values = [1.5, -0, NaN, object, symbol, null, undefined, 'text', false, true, 3, 0n];
for (var k = 0; k < values.length; k++) {
    for (var a of [[0, 1], [object, 1]]) {
        check(put(a, -0, values[k]), values[k], 'assignment result');
        check(a[0], values[k], 'stored identity');
        check(a.length, 2, 'length');
    }
}
var a = [1];
check(put(a, 3, object), object, 'growth result');
check(a.length, 4, 'growth length');
check(1 in a, false, 'growth hole');
check(a[3], object, 'growth value');
// The last array index is 2**32 - 2, beyond the signed i32 range.
for (var i of [2147483647, 2147483648, 4294967294]) {
    for (var a of [[0], [object]]) {
        put(a, i, symbol);
        check(a[i], symbol, 'sparse index');
        check(a.length, i + 1, 'sparse index length');
        check(a[0] === symbol, false, 'no saturated store');
    }
}
for (var i of [-2147483649, -2147483648, -1, 0.5,
    4294967295, 4294967296, NaN, Infinity, -Infinity]) {
    for (var a of [[0], [object]]) {
        put(a, i, symbol);
        check(a[i], symbol, 'unusual key');
        check(a.length, 1, 'unusual key length');
        check(a[0] === symbol, false, 'no saturated store');
    }
}
// An inherited setter observes the original receiver and value exactly once.
for (var a of [new Array(2), [object, 0]]) {
    delete a[1];
    var proto = Object.create(Array.prototype), calls = 0;
    Object.defineProperty(proto, '1', {set: function (v) {
        calls++; check(this, a, 'setter receiver'); check(v, symbol, 'setter value');
    }});
    Object.setPrototypeOf(a, proto);
    put(a, 1, symbol);
    check(calls, 1, 'setter once');
    check(Object.prototype.hasOwnProperty.call(a, '1'), false, 'setter no own cell');
}
for (var a of [[1], [object]]) {
    Object.freeze(a);
    put(a, 0, symbol);
    check(a[0] === symbol, false, 'frozen cell');
}
var maxProto = Object.create(Array.prototype), maxCalls = 0;
Object.defineProperty(maxProto, '2147483647', {set: function (v) {
    maxCalls++; check(v, object, 'max signed index value');
}});
var maxArray = [0];
Object.setPrototypeOf(maxArray, maxProto);
put(maxArray, 2147483647, object);
check(maxCalls, 1, 'max signed index setter');
check(maxArray.length, 1, 'max signed index length');
function strictPut(a, i, v) { 'use strict'; a[+i] = v; }
var threw = false;
try { strictPut(Object.freeze([1]), 0, object); } catch (e) { threw = e instanceof TypeError; }
check(threw, true, 'strict frozen rejection');
var frozen = Object.freeze([1.25, -0, NaN]), frozenAlias = frozen;
put(frozen, 0, object);
check(frozenAlias[0], 1.25, 'frozen numeric alias');
check(frozenAlias[1], -0, 'frozen negative zero');
check(frozenAlias[2], NaN, 'frozen NaN');
check(Object.getOwnPropertyDescriptor(frozen, '0').writable, false, 'frozen descriptor');
check(Object.isFrozen(frozen), true, 'still frozen');
var frozenHole = [0, , 2], frozenProto = Object.create(Array.prototype), holeCalls = 0;
Object.defineProperty(frozenProto, '1', {set: function (v) {
    holeCalls++; check(v, object, 'frozen hole setter value');
}});
Object.setPrototypeOf(frozenHole, frozenProto);
Object.freeze(frozenHole);
put(frozenHole, 1, object);
check(holeCalls, 1, 'frozen hole uses inherited setter');
check(Object.prototype.hasOwnProperty.call(frozenHole, '1'), false, 'frozen hole stays absent');
(function (v) { put(arguments, 0, object); check(v, object, 'argument alias'); })(1);
for (var Kind of [Int8Array, Uint8Array, Int16Array, Uint16Array, Int32Array,
    Uint32Array, Float32Array, Float64Array]) {
    var view = new Kind(4), converted = 0;
    var value = {valueOf: function () { converted++; return 7; }};
    check(put(view, 1, value), value, 'typed assignment result');
    check(view[1], 7, 'typed conversion');
    check(converted, 1, 'typed coercion once');
    put(view, 2, 19); check(view[2], 19, 'typed Number');
    put(view, 2147483648, 23); check(view[0], 0, 'typed saturated index');
}
var dv = new DataView(new ArrayBuffer(8));
put(dv, 1, object); check(dv[1], object, 'DataView property');
for (var Kind of [BigInt64Array, BigUint64Array]) {
    var view = new Kind(2), threw = false;
    try { put(view, 0, 1); } catch (e) { threw = e instanceof TypeError; }
    check(threw, true, 'BigInt rejects Number');
    put(view, 1, 9n); check(view[1], 9n, 'BigInt store');
}
print('numeric stores ok');
