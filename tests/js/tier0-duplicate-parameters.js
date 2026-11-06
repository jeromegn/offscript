function check(value, message) { if (!value) throw new Error(message); }
function duplicate(a, a) {
    check(a === 2, 'last initializer');
    a = 3;
    check(arguments[0] === 1 && arguments[1] === 3, 'only last mapped');
    arguments[0] = 4;
    check(a === 3, 'earlier index independent');
    arguments[1] = 5;
    check(a === 5, 'last index aliases');
    return function () { return a; };
}
function missing(a, a) {
    check(a === undefined, 'missing last argument overwrites first');
    a = 7;
    check(arguments[0] === 1, 'missing duplicate remains unmapped');
}
function registers(a, b, a) { return a + b; }
check(registers.length === 3 && duplicate.length === 2, 'formal length metadata');
for (var i = 0; i < 4; i++) {
    check(duplicate(1, 2)() === 5, 'captured duplicate');
    missing(1);
    check(registers(1, 2, 3) === 5, 'duplicate without arguments');
    check(Number.isNaN(registers(1, 2)), 'missing register duplicate');
}
console.log('tier0 duplicate parameters ok');
