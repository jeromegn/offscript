function check(value, message) {
    if (!value) throw new Error('object-literal-cache-hint: ' + message);
}

// These layouts deliberately share the compiler's 256-entry cache slot.
// A cache hint must never bypass exact relocated-key verification.
function first(value) { return {collision8: value, b: 2, c: 3}; }
function second(value) { return {collision21: value, b: 4, c: 5}; }
function unicode(value) { return {'\ud800': value, '\u00e9': 2, 'e\u0301': 3, '\ud83d\ude00': 4}; }
function six(value) { return {a: value, b: 2, c: 3, d: 4, e: 5, f: 6}; }
for (var i = 0; i < 160; i++) {
    var a = first(i);
    var b = second(i + 1);
    var u = unicode(i);
    var s = six(i);
    check(a.collision8 === i && !Object.hasOwn(a, 'collision21'), 'first collision');
    check(b.collision21 === i + 1 && !Object.hasOwn(b, 'collision8'), 'second collision');
    check(a.b === 2 && b.b === 4 && a.c === 3 && b.c === 5, 'independent collision values');
    check(Object.keys(a).join(',') === 'collision8,b,c', 'first collision keys');
    check(Object.keys(b).join(',') === 'collision21,b,c', 'second collision keys');
    check(u['\ud800'] === i && u['\u00e9'] === 2 && u['e\u0301'] === 3 && u['\ud83d\ude00'] === 4,
          'UTF-16 key hashing');
    check(Object.keys(u).length === 4 && s.f === 6 && s.a === i, 'logical counts');
    Object.defineProperty(a, 'b', {get: function () { return 9; }, enumerable: true, configurable: true});
    check(a.b === 9 && first(-1).b === 2, 'attributes do not poison literal cache');
    Object.freeze(b);
    check(Object.isFrozen(b) && second(-1).collision21 === -1, 'frozen shape independence');
}
var numeric = {1e3: 1, 1001n: 2, '1002': 3};
check(numeric['1000'] === 1 && numeric['1001'] === 2 && numeric['1002'] === 3, 'numeric key names');
print('object literal cache hint ok');
