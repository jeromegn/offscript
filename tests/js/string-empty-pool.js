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
