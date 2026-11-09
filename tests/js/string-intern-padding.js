function eq(actual, expected, label) {
    if (actual !== expected) throw new Error('intern padding: ' + label);
}

function check(key, expected, label) {
    var object = {};
    object[key] = label;
    eq(object[expected], label, 'lookup ' + label);
    eq(Object.keys(object)[0], expected, 'enumeration ' + label);
    var grown = key + '!';
    var wider = key + '\u4e2d';
    eq(Object.getOwnPropertyNames(object)[0], expected, 'stored name ' + label);
    eq(object[grown], undefined, 'longer key ' + label);
    eq(object[wider], undefined, 'wider key ' + label);
    eq(Object.getOwnPropertyDescriptor(object, expected).value, label, 'descriptor ' + label);
    object[expected] = 'updated';
    eq(Object.keys(object).length, 1, 'deduplicated key ' + label);
    eq(object[key], 'updated', 'same key ' + label);
    delete object[key];
    eq(Object.keys(object).length, 0, 'deleted ' + label);
    object[key] = 'again';
    eq(object[expected], 'again', 'reinserted ' + label);
    eq(key, expected, 'immutable key ' + label);
}

var lengths = [2, 3, 4, 5, 6, 7, 8, 9, 13, 15, 16, 17, 31, 32, 33, 63, 64, 65];
for (var i = 0; i < lengths.length; i++) {
    var n = lengths[i];
    var ascii = 'a'.repeat(n) + 'b';
    check(ascii, 'a'.repeat(n) + 'b', 'ascii-' + n);
    check(ascii.slice(1), 'a'.repeat(n - 1) + 'b', 'slice-' + n);
    var wide = '\u4e2d'.repeat(n) + '\ud800';
    check(wide, '\u4e2d'.repeat(n) + '\ud800', 'wide-' + n);
    check(wide.slice(1), '\u4e2d'.repeat(n - 1) + '\ud800', 'wide-slice-' + n);
}
check(String.fromCharCode(0xe9, 0xff, 0, 97, 98) + 'c', '\u00e9\u00ff\u0000abc', 'latin-nul');
// Names above the linked runtime's 64-unit registration limit also use the
// per-object interner in ordinary CLI execution. Cover matching physical
// buckets, the adjacent larger bucket, and both one- and two-byte views.
var longLengths = [66, 68, 72, 73, 80, 81, 128, 129];
for (var j = 0; j < longLengths.length; j++) {
    var size = longLengths[j];
    check('x'.repeat(size).slice(1), 'x'.repeat(size - 1), 'long-ascii-' + size);
    check('\u4e2d'.repeat(size).slice(1), '\u4e2d'.repeat(size - 1), 'long-wide-' + size);
}
print('intern padding ok');
