(function (argument) {
    function check(value, expected) {
        if (value !== expected) throw new Error(value + ' !== ' + expected);
    }
    var before = read();
    var later = argument;
    function read() { return later; }
    check(before, undefined);
    check(read(), 7);
    var later;
    var sibling = () => later;
    check(sibling(), 7);
    var arguments;
    var own = function (value) { return arguments[0]; };
    var lexical = () => arguments[0];
    check(own(11), 11);
    check(lexical(), 7);
    var outside = 13;
    var arrow = (parameter) => {
        function capture() { return following + parameter + outside; }
        var following = 17;
        return capture();
    };
    check(arrow(19), 49);
})(7);
print('stream catalog ok');
