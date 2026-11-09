function eq(actual, expected) {
    if (!Object.is(actual, expected)) throw new Error(actual + ' != ' + expected);
}
function duplicate(a, a) {
    var snapshot = arguments;
    return {args: snapshot, get: function() { return a; }, set: function(value) { a = value; }};
}
var missing = duplicate(1);
eq(missing.args[0], 1); eq(missing.get(), undefined);
missing.args[0] = 9; eq(missing.get(), undefined);
missing.set(10); eq(missing.args[0], 9);
var paired = duplicate(1, 2);
eq(paired.get(), 2); paired.args[0] = 3; eq(paired.get(), 2);
paired.args[1] = 4; eq(paired.get(), 4);
paired.set(5); eq(paired.args[1], 5); eq(paired.args[0], 3);
delete paired.args[1]; paired.set(6); eq(paired.args[1], undefined);
var second = duplicate(7, 8); eq(second.args[1], 8); eq(paired.get(), 6);
function shadow(arguments, a) { return [arguments, a]; }
eq(shadow(11, 12)[0], 11); eq(shadow(11, 12)[1], 12);
function parameter(a, b) {
    var snapshot = arguments;
    function change(value) { a = value; }
    return {args: snapshot, change: change, read: function() { return a; }};
}
var object = {}, held = parameter(object, -0);
eq(held.args[0], object); eq(held.args[1], -0);
held.change(13); eq(held.args[0], 13);
held.args[0] = 14; eq(held.read(), 14);
Object.defineProperty(held.args, '0', {value: 15, writable: false});
held.change(16); eq(held.args[0], 15); eq(held.read(), 16);
var fresh = parameter(17, 18); eq(fresh.args[0], 17);
eq(held.args[0], 15); eq(second.args[1], 8);
