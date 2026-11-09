function check(actual, expected, label) {
    if (!Object.is(actual, expected)) throw new Error(label + ': ' + String(actual));
}
function put(a, i, v) { return a[+i] = v; }
function strictPut(a, i, v) { 'use strict'; return a[+i] = v; }
var a = [1, 2, 3, 4];
for (var value of [3.5, -0, NaN, Infinity, -Infinity, 2 ** 53, -1e100]) {
    check(put(a, 1, value), value, 'assignment result');
    check(a[1], value, 'numeric cell');
    check(1 in a, true, 'cell present');
}
// The numeric Array hole payload must be canonicalized when stored as a value.
var nan = new Float64Array(1), bits = new Uint32Array(nan.buffer);
bits[0] = 1; bits[1] = 0x7ff40000;
put(a, 1, nan[0]);
check(1 in a, true, 'NaN payload present');
check(Number.isNaN(a[1]), true, 'NaN payload value');
put(a, -0, 12); check(a[0], 12, 'negative zero index');
put(a, 8, 18); check(a.length, 9, 'growth'); check(6 in a, false, 'growth holes');
put(a, 0.5, 19); check(a['0.5'], 19, 'fractional property');
put(a, -1, 20); check(a['-1'], 20, 'negative property');
put(a, 2, 'mixed'); check(a[2], 'mixed', 'boxed storage transition');
check(Number.isNaN(a[1]), true, 'NaN after transition');
var frozen = Object.freeze([1, 2]);
put(frozen, 0, 9); check(frozen[0], 1, 'frozen sloppy');
var threw = false;
try { strictPut(frozen, 0, NaN); } catch (e) { threw = e instanceof TypeError; }
check(threw, true, 'frozen strict');
var fixedLength = [1, 2]; Object.defineProperty(fixedLength, 'length', {writable: false});
put(fixedLength, 0, 11); check(fixedLength[0], 11, 'writable existing cell');
put(fixedLength, 2, 12); check(fixedLength.length, 2, 'readonly length');
var seen = 0;
Object.defineProperty(Array.prototype, '1', {set: function(v) {seen = v;}, configurable: true});
var holes = [1, , 3]; put(holes, 1, 77); check(seen, 77, 'inherited hole setter');
check(Object.prototype.hasOwnProperty.call(holes, '1'), false, 'setter leaves hole');
delete Array.prototype[1];
var callbacks = [1, 2, 3];
for (var round = 0; round < 6; round++) {
    callbacks.forEach(function() {});
    put(callbacks, 0, round + 0.25);
    check(callbacks[0], round + 0.25, 'store between callback passes');
}
