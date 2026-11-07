// Force FERROSCRIPT_STATEMENT_REGIONS=1 to exercise small fixtures too.
function check(value, expected) {
    if (value !== expected) throw new Error(String(value) + ' != ' + String(expected));
}
(function(seed) {
    var value = seed;
    var read = () => value;
    function forward() { return value; }
    var holders = [];
    for (let i = 0; i < 3; i++) holders.push(() => i + value);
    { let value = 7; holders.push(() => value); }
    try { value += 2; } finally { value += 3; }
    check(read(), 6);
    check(forward(), 6);
    check(holders[0](), 6);
    check(holders[2](), 8);
    check(holders[3](), 7);
    var annex = 'old';
    if (seed) { function annex() { return 'new'; } }
    check(annex(), 'new');
    class C {
        #value = value;
        get() { return () => this.#value; }
    }
    check(new C().get()(), 6);
    function cleanup() {
        try { return value; } finally { value++; }
    }
    check(cleanup(), 6);
    check(read(), 7);
})(1);
// Each file also runs in a whole module without a dynamic compiler.
if (typeof globalThis.eval === 'function') {
    var source = '(function(seed) { var \\u0061 = seed; var aVeryLongIdentifierForRegionOwnership = 9; ' +
        'var first = function() { return a; }; function later() { return a; } ' +
        'a += 1;'.repeat(22000) +
        'try { a += 2; } finally { a += 3; } ' +
        'return [first(), later(), aVeryLongIdentifierForRegionOwnership]; })(1)';
    var result = (0, globalThis.eval)(source);
    check(result[0], 22006);
    check(result[1], 22006);
    check(result[2], 9);

}
print('statement regions ok');
