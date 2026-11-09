function eq(actual, expected, label) {
    if (actual !== expected) throw new Error('string-empty-pool: ' + label);
}

var saved = ''.slice(1);
var part = '';
for (var i = 0; i < 100; i++) {
    var values = [String(), 'abc'.slice(8), 'abc'.substring(2, 2),
        'abc'.repeat(0), '   '.trim(), [].join(','), 'abc'.replace('abc', ''),
        `${part}${part}`, JSON.parse('""')];
    for (var k = 0; k < values.length; k++) {
        var empty = values[k];
        eq(typeof empty, 'string', 'primitive');
        eq(empty.length, 0, 'length');
        eq(empty, saved, 'empty value');
        eq(empty + 'x', 'x', 'append');
        eq('y' + empty, 'y', 'prepend');
        eq(empty, '', 'unchanged after concatenation');
        eq(empty.slice(), '', 'empty slice');
        eq(JSON.stringify(empty), '""', 'JSON');
    }
}
// Appends from shared empties must never grant them mutable spare capacity.
for (var unit of ['x', '\u00e9', '\u0100', '\ud800']) {
    var fromSlice = 'abc'.slice(9);
    var fromJoin = [].join();
    var appended = fromSlice + unit;
    var other = fromJoin + unit + unit;
    eq(appended, unit, 'append from empty');
    eq(other, unit.repeat(2), 'independent empty append');
    eq(fromSlice, '', 'empty slice survives append');
    eq(fromJoin, '', 'empty join survives append');
    eq(saved, '', 'saved empty survives append');
}
var joinOrder = '';
var emptyLike = {
    get length() { joinOrder += 'length;'; return 0; },
    get 0() { throw new Error('empty join read an element'); }
};
var separator = { toString: function () { joinOrder += 'separator;'; return ','; } };
eq(Array.prototype.join.call(emptyLike, separator), '', 'empty array-like join');
eq(joinOrder, 'length;separator;', 'empty join conversion order');
var separatorError = {};
try {
    [].join({ toString: function () { throw separatorError; } });
    throw new Error('empty join skipped separator conversion');
} catch (error) {
    eq(error, separatorError, 'empty join propagates separator exception');
}
var first = new String(saved);
var second = new String('abc'.slice(8));
eq(first === second, false, 'boxed identity');
first.tag = 7;
eq(second.tag, undefined, 'boxed property isolation');
eq(first.valueOf(), '', 'boxed value');
eq(Object.keys(second).length, 0, 'no indexed properties');
var length = Object.getOwnPropertyDescriptor(second, 'length');
eq(length.value, 0, 'boxed length');
eq(length.writable, false, 'length attributes');
eq(saved, '', 'saved empty survives');
print('empty string pool ok');
