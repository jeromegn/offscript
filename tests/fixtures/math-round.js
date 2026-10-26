function eq(actual, expected) {
    if (actual !== expected && !(actual !== actual && expected !== expected)) throw new Error(actual + ' != ' + expected);
    if (actual === 0 && 1 / actual !== 1 / expected) throw new Error('wrong zero sign');
}
eq(Math.round(), NaN); eq(Math.round(undefined), NaN); eq(Math.round(NaN), NaN);
eq(Math.round(1 / 0), 1 / 0); eq(Math.round(-1 / 0), -1 / 0);
eq(Math.round(0), 0); eq(Math.round(-0), -0);
eq(Math.round(-0.5), -0); eq(Math.round(-0.1), -0); eq(Math.round(-5e-324), -0);
eq(Math.round(0.5), 1); eq(Math.round(0.49999999999999994), 0);
eq(Math.round(-0.5000000000000001), -1);
eq(Math.round(1.5), 2); eq(Math.round(-1.5), -1);
eq(Math.round(4503599627370495.5), 4503599627370496);
eq(Math.round(4503599627370497), 4503599627370497);
eq(Math.round(-4503599627370497), -4503599627370497);
eq(Math.round(9007199254740992), 9007199254740992);
eq(Math.round('2.5'), 3); eq(Math.round(null), 0); eq(Math.round(true), 1);
var calls = 0;
eq(Math.round({ valueOf: function () { calls++; return -2.5; } }), -2);
eq(calls, 1);
function typeError(value) {
    var caught = false;
    try { Math.round(value); } catch (error) { caught = error.name === 'TypeError'; }
    eq(caught, true);
}
typeError(Symbol('number')); typeError(1n);
typeError({ valueOf: function () { return 1n; } });
var sentinel = {}, caught;
try { Math.round({ valueOf: function () { throw sentinel; } }); } catch (error) { caught = error; }
eq(caught, sentinel);
var saved = Math.round;
Math.round = function () { return 42; }; eq(Math.round(1.5), 42);
Math.round = saved; eq(Math.round(1.5), 2);
print('math round ok');
