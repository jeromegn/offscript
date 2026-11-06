// This ordinary child remains native because BigInt literals do not interpret.
// Native statistics must report its eager Boa body, even before make promotes.
function make(n) {
  return function add(value) {
    var exact = 0n;
    if (exact !== 0n) throw new Error('BigInt changed');
    return n + value;
  };
}
var a = make(10), b = make(20), c = make(30);
print(a(1)); print(b(2)); print(c(3)); print(a(4));
