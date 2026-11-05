// Only the factory is eligible for bytecode. Its child stays native.
// A BigInt literal retains this fallback boundary now that generators interpret.
function make(x) {
    var value = x;
    return function* (add) { try { var nativeOnly = 0n; value += add; return value; } finally {} };
}
var a = make(10), b = make(20), c = make(30);
print(a(1).next().value); print(b(2).next().value); print(c(3).next().value); print(a(4).next().value);
