// UTF-8 and astral positions before creation sites: café 😀
function outer(seed) {
    var shared = seed;
    function make(step) {
        var local = 0;
        function read() { return shared + local; }
        // Keep this child's body native: the factory must still be interpreted.
        var write = function (n) { try { shared += n; local += step; } finally {} };
        return {read: read, write: write, arrow: (n) => shared + local + n};
    }
    return make;
}
var make = outer(10);
var a = make(2), b = make(3);
print(a.read()); a.write(4); print(a.read()); print(b.read());
print(a.arrow(1)); b.write(5); print(a.read()); print(b.arrow(2));
for (var i = 0; i < 4; i++) { a.write(1); print(a.read()); }
function namedFactory() {
    return function self(n) { return n ? self(n - 1) : self; };
}
var named = namedFactory(); print(named(3) === named); print(named.name);
function names() {
    var fn = function () {};
    var assigned; assigned = () => 1;
    var o = {value: function () {}, ['computed']: () => 2, '__proto__': function () {}};
    return [fn.name, assigned.name, o.value.name, o.computed.name, Object.getPrototypeOf(o).name].join('|');
}
print(names());
function hoisted(n) { return read(); function read() { return n + 1; } }
print(hoisted(8)); print(hoisted(9)); print(hoisted(10));

for (var j = 0; j < 2048; j++) { make(j); }
print(a.read());
print('tier0 factories ok');
