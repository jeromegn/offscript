function check(value, expected) {
    if (value !== expected) throw new Error(String(value) + ' != ' + String(expected));
}
const leaves = {
    first: function () {},
    second: function () {},
    nullA: function () { return null; },
    nullB: function () { return null; },
    numberA: function () { return 7; },
    numberB: function () { return 7; }
};
check(leaves.first === leaves.second, false);
check(leaves.first.prototype === leaves.second.prototype, false);
check(leaves.first.toString(), leaves.second.toString());
check(leaves.first.name, 'first');
check(leaves.second.name, 'second');
leaves.first.prototype.marker = 9;
check(leaves.second.prototype.marker, undefined);
leaves.first.marker = 10;
check(leaves.second.marker, undefined);
for (let i = 0; i < 6; i++) {
    check(leaves.first(), undefined);
    check(leaves.second(), undefined);
    check(leaves.nullA(), null);
    check(leaves.nullB(), null);
    check(leaves.numberA(), 7);
    check(leaves.numberB(), 7);
    check(new leaves.first() instanceof leaves.second, false);
}
function make(value) { return function () { return value; }; }
const capturedA = make(1), capturedB = make(2);
for (let i = 0; i < 6; i++) {
    check(capturedA(), 1);
    check(capturedB(), 2);
}
print('shared leaf bodies');
