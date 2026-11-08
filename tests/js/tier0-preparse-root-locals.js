function assert(actual, expected) {
    if (actual !== expected) throw new Error(actual + ' !== ' + expected);
}

function locals(parameter) {
    var value = parameter;
    value += parameter;
    var closures = [];
    {
        let value = 10;
        value += parameter;
        closures.push(function () { return value + parameter; });
    }
    closures.push(function () { value += parameter; return value; });
    // Uses preceding a var declaration still resolve in the completed scope.
    assert(later, undefined);
    later = value;
    var later;
    closures.push(function () { return later; });
    return closures;
}
var closures = locals(3);
assert(closures[0](), 16);
assert(closures[1](), 9);
assert(closures[1](), 12);
assert(closures[2](), 6);

// A root parameter remains local through a lexical shadow and a child whose
// free reference must still capture the shadow's distinct binding.
function shadow(parameter) {
    parameter += 1;
    {
        let parameter = 20;
        parameter += 2;
        return function () { return parameter; };
    }
}
assert(shadow(1)(), 22);
function recursive(n) {
    var recur = function self(n) { return n ? self(n - 1) + 1 : 0; };
    return recur(n);
}
assert(recursive(4), 4);
print('preparse root locals ok');
