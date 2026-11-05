var allocationSize = 1;

// A class's private self-binding must not keep its unused outer binding alive.
function hiddenClassLifetimeFactory(n, size) {
    class Hidden {
        static data = new Uint8Array(size);
        field = Hidden;
        self() { return Hidden; }
    }
    return function () { return n; };
}
var hiddenLifetimes = [];
for (var i = 0; i < 16; i++) hiddenLifetimes.push(hiddenClassLifetimeFactory(i, allocationSize));
var total = 0;
for (var i = 0; i < hiddenLifetimes.length; ++i) total += hiddenLifetimes[i]();
print('tier0 class lifetime ' + total + ' ok');
