function eq(actual, expected, label) {
    if (actual !== expected) throw new Error('wide memory: ' + label);
}

// Literal substrings take the linear-memory UTF-16 path. Select a leading
// wide unit, a late wide unit, byte text, and lone surrogates at nonzero offsets.
var texts = ['_中文abcdef中文abcdef中文abcdef中文abcdef中文abcdef!',
             '_\ud800\udc00abcd\ud800\udc00abcd\ud800\udc00abcd\ud800\udc00abcd!',
             '_abcdefgh中文abcdefgh中文abcdefgh中文abcdefgh中文!',
             '_\u00e9\u00ffabcdef\u00e9\u00ffabcdef\u00e9\u00ffabcdef\u00e9\u00ffabcdef!',
             '_abcdefghijklmnopqrstuvwxyz0123456789!'];
var lengths = [0, 1, 2, 3, 4, 5, 8, 15, 16, 17, 31, 32];
for (var t = 0; t < texts.length; t++) {
    var text = texts[t];
    for (var i = 0; i < lengths.length; i++) {
        var length = lengths[i];
        var count = length;
        if (count > text.length - 1) count = text.length - 1;
        var actual = text.slice(1, length + 1);
        eq(actual.length, count, 'length');
        for (var j = 0; j < count; j++) eq(actual.charCodeAt(j), text.charCodeAt(j + 1), 'unit');
        eq(text.substring(1, length + 1), actual, 'substring');
        eq(text.substr(1, length), actual, 'substr');
        eq(('[' + actual + ']').slice(1, count + 1), actual, 'copy back');
    }
}
print('wide memory strings ok');
