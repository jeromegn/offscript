// The factory and its generator child both interpret, including BigInt literals.
// Retain the historical filename for the original native-child regression.
function make(x) {
    var value = x;
    return function* (add) { try { var nativeOnly = 0n; value += add; return value; } finally {} };
}
var a = make(10), b = make(20), c = make(30);
print(a(1).next().value); print(b(2).next().value); print(c(3).next().value); print(a(4).next().value);
