function eq(actual, expected) {
    if (actual !== expected) throw new Error(actual + ' != ' + expected);
}
function make() { return [0, 1, 2, 3.5, 4294967296, -0]; }
var a = make(), b = make();
var old = a[1]++;
eq(old, 1); eq(a[1], 2); eq(b[1], 1);
var captured = 3.5;
function readCaptured() { return captured; }
var saved = captured;
captured++;
eq(saved, 3.5); eq(readCaptured(), 4.5); eq(b[3], 3.5);
var object = { x: 2 }, savedValue = object.x;
object.x += 4;
eq(savedValue, 2); eq(object.x, 6); eq(b[2], 2);
eq(1 / a[0], 1 / 0); eq(1 / a[5], -1 / 0);
eq(a[0], a[5]); eq(a[4] + 1, 4294967297);
var nan = 0 / 0;
eq(nan === nan, false); eq(nan !== nan, true);
// Wrapper objects and arrays retain observable identity, even when their
// primitive contents can share immutable storage.
var first = new Number(3.5), second = new Number(3.5);
eq(first === second, false); eq(a === b, false);
first.marker = 8; eq(second.marker, undefined);
// Conversions and callbacks still happen in order and exactly once.
var trace = '';
var value = { valueOf: function () { trace += 'v'; return 2; } };
eq(value + 1, 3); eq(trace, 'v');
function nested(flag) {
    if (flag) return [7, 7];
    try { throw 8; } catch (caught) { return [caught, 9]; }
}
eq(nested(true)[0], 7); eq(nested(false)[1], 9);
// Temporary-local facts cannot leak through branches or loop iterations.
function choose(flag) { var n = 1; if (flag) n = 2; return [n]; }
eq(choose(false)[0], 1); eq(choose(true)[0], 2);
function changing() {
    var n = 3, total = 0;
    for (var i = 0; i < 4; i++) { total += [n][0]; n = i; }
    return total;
}
eq(changing(), 6);
print('constant numbers ok');
