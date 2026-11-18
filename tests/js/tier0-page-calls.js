// Register returns must use the current argument vector, including missing
// arguments. A callee can escape that vector via arguments or a closure.
function second(a, b) { return b; }
function unset(x) { var y; return y; }
function saved(a, b) { return arguments; }
function invoke(f, a, b) { return f(a, b); }
var object = {};
for (var j = 0; j < 12; ++j) {
    if (second(object) !== undefined || second(1, object, 3) !== object ||
        unset(9) !== undefined || invoke(second, 1, object) !== object)
        throw Error("register return");
    var first = saved(j);
    var later = saved(j + 1, object);
    if (first.length !== 1 || first[0] !== j || later[1] !== object)
        throw Error("argument alias");
}

function update(x) { x++; return x; }
function down(x) { --x; return x; }
var count = 0;
if (update({valueOf() { count++; return "4"; }}) !== 5 ||
    count !== 1 || down(0n) !== -1n || update(-0) !== 1)
    throw Error("update coercion");
var thrown = {};
try {
    down({ valueOf() { throw thrown; } });
    throw Error("missing exception");
} catch (e) { if (e !== thrown) throw e; }
print("page calls ok");
