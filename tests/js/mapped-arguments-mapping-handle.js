function same(actual, expected) {
    if (!Object.is(actual, expected)) throw new Error('mapped arguments mismatch');
}
function five(a, b, c, d, e) {
    var args = arguments;
    return {
        args: args,
        get: function () { return [a, b, c, d, e]; },
        set: function (value) { a = value; e = value; }
    };
}
var empty = five(), short = five(-0), value = {}, full = five(value, 2, 3, 4, 5, 6);
same(empty.args.length, 0); empty.set(7); same(empty.args[0], undefined);
same(short.args[0], -0); short.set(8); same(short.args[0], 8);
same(short.args[4], undefined); same(short.get()[4], 8);
same(full.args[0], value); same(full.args[5], 6);
full.args[4] = 9; same(full.get()[4], 9);
same(short.get()[0], 8);
delete full.args[0]; full.set(10);
same(full.args[0], undefined); same(full.get()[0], 10); same(full.args[4], 10);
Object.defineProperty(full.args, '4', { get: function () { return 11; } });
full.set(12); same(full.args[4], 11); same(full.get()[4], 12);

// A duplicate's last formal can be outside the actual list: its earlier
// index stays unmapped even though the mapping handle initially exists.
function duplicates(a, b, a, b) {
    var args = arguments;
    a = 20; b = 21;
    return args;
}
var partial = duplicates(1, 2);
same(partial[0], 1); same(partial[1], 2);
var complete = duplicates(1, 2, 3, 4);
same(complete[0], 1); same(complete[1], 2);
same(complete[2], 20); same(complete[3], 21);
function shadow(arguments, a) { a = 22; return arguments; }
same(shadow(value, 1), value);
same(shadow(full.args, 1), full.args);
full.args[1] = 31; same(full.get()[1], 31);

function strict(a) { 'use strict'; var args = arguments; a = 23; return args; }
function defaulted(a = 1) { var args = arguments; a = 24; return args; }
same(strict(3)[0], 3); same(defaulted(4)[0], 4);
print('mapped arguments handles ok');
