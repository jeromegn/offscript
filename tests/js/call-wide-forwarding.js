function check(actual, expected) {
    if (!Object.is(actual, expected)) throw new Error(actual + ' != ' + expected);
}
function capture() { 'use strict'; return [this, arguments]; }
var receiver = {}, object = {};
// Reflect.apply reaches the generic call entry for every argument count.
// Retain snapshots across subsequent calls and mutate both sides independently.
var held = [];
for (var count = 0; count <= 40; count++) {
    var values = [receiver];
    for (var i = 0; i < count; i++) values.push(i === 1 ? object : i);
    var result = Reflect.apply(Function.prototype.call, capture, values);
    check(result[0], receiver);
    check(result[1].length, count);
    for (var i = 0; i < count; i++) check(result[1][i], i === 1 ? object : i);
    values[1] = 900;
    if (count) check(result[1][0], 0);
    held.push(result[1]);
}
for (var count = 1; count <= 40; count++) {
    check(held[count][0], 0);
    held[count][0] = count;
}
for (var count = 1; count <= 40; count++) check(held[count][0], count);
check(capture.call(null, 1, 2, 3, 4, 5, 6)[1][5], 6);
var bound = capture.bind(receiver, object);
var result = bound.call(null, 1, 2, 3, 4, 5, 6);
check(result[0], receiver); check(result[1][0], object); check(result[1][6], 6);
var calls = 0;
var proxy = new Proxy(capture, {
    apply: function(target, self, args) {
        calls++; check(args.length, 6); return Reflect.apply(target, self, args);
    }
});
check(proxy.call(receiver, 1, 2, 3, 4, 5, 6)[0], receiver);
check(calls, 1);
try { Function.prototype.call.call({}, 1, 2, 3, 4, 5, 6); throw 0; }
catch (error) { check(error instanceof TypeError, true); }
