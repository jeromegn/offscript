function check(value, expected) {
    if (value !== expected) throw new Error(String(value) + ' != ' + String(expected));
}
// Cold declarations, private identifiers, quoted keys and `in` strings all
// contribute to the same static-name prefix, including non-scalar code units.
function coldNames() {
    function neverCalled() { return { "cold-only-key": 1 }; }
    return { "same-key": 2, "\uD800": 3, "\u{10000}": 4, "\uE000": 5 };
}
class NameHolder {
    #privateName = 6;
    read() { return this.#privateName; }
}
for (var i = 0; i < 4; i++) {
    var object = coldNames();
    check(object['same-key'], 2);
    check('\uD800' in object, true);
    check(object['\uD800'], 3);
    check(object['\u{10000}'], 4);
    check(object['\uE000'], 5);
    check(Object.keys(object).join('|'), 'same-key|\uD800|\u{10000}|\uE000');
    check(new NameHolder().read(), 6);
}
print('preparation names');
