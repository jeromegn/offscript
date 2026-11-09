function eq(actual, expected) {
    if (!Object.is(actual, expected)) throw new Error(actual + ' != ' + expected);
}
function strict(a, b, c, d) { 'use strict'; return [this, a, b, c, d]; }
function sloppy(a, b, c, d) { return [this, a, b, c, d]; }
var object = {}, receiver = {}, global = this;
for (var count = 0; count <= 6; count++) {
    var args = [object, -0, NaN, undefined, 5, 6];
    args.length = count;
    var result = strict.apply(receiver, args);
    eq(result[0], receiver);
    for (var i = 0; i < 4; i++) eq(result[i + 1], args[i]);
}
eq(strict.apply(null, [1])[0], null);
eq(strict.apply(undefined, [1])[0], undefined);
eq(sloppy.apply(null, [1])[0], global);
eq(sloppy.apply(5, [1])[0].valueOf(), 5);
var arrow = (function() { 'use strict'; return a => [this, a]; }).call(receiver);
eq(arrow.apply(object, [7])[0], receiver);
eq(arrow.apply(object, [7])[1], 7);
var order = '';
var source = {
    get length() { order += 'L'; return 4; },
    get 0() { order += '0'; return object; },
    get 1() { order += '1'; this.length = 0; return strict.apply(null, [2])[1]; },
    get 2() { order += '2'; return -0; },
    get 3() { order += '3'; return NaN; },
    get [Symbol.iterator]() { throw new Error('iterator'); }
};
var result = strict.apply(receiver, source);
eq(order, 'L0123'); eq(result[1], object); eq(result[2], 2);
eq(result[3], -0); eq(result[4], NaN);
order = '';
var proxy = new Proxy({length: 3, 0: object, 1: -0, 2: NaN}, {
    get: function(target, key, self) { order += key; return Reflect.get(target, key, self); }
});
result = strict.apply(receiver, proxy);
eq(order, 'length012'); eq(result[1], object); eq(result[2], -0); eq(result[3], NaN);
var inherited = Object.create({1: object}); inherited.length = 3; inherited[0] = 10;
result = strict.apply(receiver, inherited);
eq(result[1], 10); eq(result[2], object); eq(result[3], undefined);
var marker = {};
try { strict.apply(null, {length: 2, get 0() { throw marker; }, get 1() { throw 0; }}); throw 0; }
catch (error) { eq(error, marker); }
eq(strict.apply(receiver, [9])[1], 9);
try { Function.prototype.apply.call({}, null, {get length() { throw 0; }}); throw 0; }
catch (error) { eq(error instanceof TypeError, true); }
function capture() { 'use strict'; return arguments; }
var input = [object, 2], first = capture.apply(null, input), second = capture.apply(null, [3]);
input[0] = 99; second[0] = 100;
eq(first[0], object); eq(first[1], 2);
var bound = strict.bind(receiver, object);
eq(bound.apply(null, [2, 3])[2], 2);
eq(Math.max.apply(null, [1, 4, 2]), 4);
var revocable = Proxy.revocable(strict, {}); revocable.revoke();
try { revocable.proxy.apply(null, [1]); throw 0; }
catch (error) { eq(error instanceof TypeError, true); }
