function same(actual, expected, label) {
    if (!Object.is(actual, expected)) throw new Error(label + ': ' + String(actual));
}
function put(a, i, value) { return a[+i] = +value; }
function strictPut(a, i, value) { 'use strict'; return a[+i] = +value; }
var a = ['mixed', null, {}, false], alias = a;
for (var value of [3.5, -0, NaN, Infinity, -Infinity, 2 ** 53, -1e100]) {
    same(put(a, 1, value), value, 'assignment result');
    same(alias[1], value, 'aliased own cell');
    same(1 in a, true, 'cell present');
}
put(a, -0, 12); same(a[0], 12, 'negative zero index');
for (var index of [-1, 0.5, NaN, Infinity, 2147483648, 4294967295]) {
    put(a, index, 13); same(a[String(index)], 13, 'unusual index');
}
var fixed = ['mixed', 2];
Object.defineProperty(fixed, 'length', {writable: false});
put(fixed, 1, 14); same(fixed[1], 14, 'readonly length own element');
put(fixed, 2, 15); same(fixed.length, 2, 'readonly length growth');
var sealed = Object.seal(['mixed', 2]);
put(sealed, 1, 16); same(sealed[1], 16, 'sealed own element');
var frozen = Object.freeze(['mixed', 2]);
put(frozen, 1, 17); same(frozen[1], 2, 'frozen sloppy');
var threw = false;
try { strictPut(frozen, 1, NaN); } catch (e) { threw = e instanceof TypeError; }
same(threw, true, 'frozen strict');
var seen = 0, described = ['mixed', 2];
Object.defineProperty(described, '1', {set: function(v) { seen = v; }, configurable: true});
put(described, 1, 18); same(seen, 18, 'own accessor');
Object.defineProperty(Array.prototype, '1', {set: function(v) { seen = v; }, configurable: true});
var holes = ['mixed', , 3];
put(holes, 1, 19); same(seen, 19, 'inherited setter');
same(Object.prototype.hasOwnProperty.call(holes, '1'), false, 'setter leaves hole');
// An existing own cell keeps priority over a prototype setter.
put(a, 1, 20); same(a[1], 20, 'own cell over inherited setter');
delete Array.prototype[1];
put(holes, 1, 21); same(holes[1], 21, 'plain hole');
put(holes, 8, 22); same(holes.length, 9, 'growth'); same(7 in holes, false, 'growth holes');
var typed = new Uint8Array(2); put(typed, 1, 257); same(typed[1], 1, 'typed fallback');
var converted = 0;
put(a, 2, {valueOf: function() { converted++; return 23; }});
same(a[2], 23, 'converted number'); same(converted, 1, 'single value conversion');
