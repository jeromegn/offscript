(function(seed, seed) {
    var outer = 10;
    var later = 4;
    var recursive = function named(n) { return n ? named(n - 1) + 1 : outer; };
    var factory = function(shadow) {
        var local = shadow;
        var read;
        { let local = 3; read = () => local + later; }
        return () => read() + local + outer;
    };
    var closure = factory(2);
    var shadow = 100;
    var parameter = function(outer) { return () => outer + later; };
    var ownArguments = function(outer) { return () => arguments[0] + later; };
    var inheritedArguments = () => () => arguments[1] + later;
    var longName = function longName(longName) { return () => longName + later; };
    outer = 11;
    later = 5;
    if (recursive(2) !== 13 || closure() !== 21 || parameter(8)() !== 13
        || ownArguments(9)() !== 14 || inheritedArguments()() !== 12
        || longName(6)() !== 11 || shadow !== 100) throw new Error('stream packet ownership');
    var readForward = function() { return forward; };
    let forward = 19;
    if (readForward() !== 19 || seed !== 7) throw new Error('stream forward binding');
})(1, 7);
print('stream packet bindings ok');
