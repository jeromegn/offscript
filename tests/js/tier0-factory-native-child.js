// Only the factory is eligible for bytecode. Its child stays native.
function make(x) {
    var value = x;
    return function (add) { try { var nativeOnly = /native/; delete nativeOnly.unused; value += add; return value; } finally {} };
}
var a = make(10), b = make(20), c = make(30);
print(a(1)); print(b(2)); print(c(3)); print(a(4));
