// Whole-list declarations must be known before any statement emits closures.
(function (argument) {
    function check(value, expected) {
        if (value !== expected) throw new Error(value + ' !== ' + expected);
    }
    var before = read();
    var later = argument;
    function read() { return later; }
    check(before, undefined);
    check(read(), 7);
    var nested;
    { let later = 11; nested = function () { return later + argument; }; }
    check(nested(), 18);
    try { throw 3; } catch (error) { var caught = () => error + later; }
    check(caught(), 10);
    var recursive = function named() { return () => named; };
    check(recursive()(), recursive);
    var arrows = [];
    for (let index = 0; index < 3; index++) arrows.push(() => index + later);
    check(arrows[0](), 7);
    check(arrows[2](), 9);
})(7);
print('stream scope declarations ok');
