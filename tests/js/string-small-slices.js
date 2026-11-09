function eq(actual, expected, label) {
    if (actual !== expected) throw new Error('small slices: ' + label);
}

var alphabet = 'abcdefghijklmnopqrstuvwxyz0123456789';
var widths = [2, 3, 4, 5, 7, 8, 9, 15, 16, 17, 23, 24, 25, 31, 32, 33];
for (var w = 0; w < widths.length; w++) {
    var length = widths[w];
    // Build a heap string; keep both it and several overlapping slices alive.
    var source = alphabet.slice(0, length - 1) + '!';
    var saved = source;
    var tail = source.slice(1);
    var head = source.substring(0, length - 1);
    var middle = source.slice(1, length - 1);
    eq(tail, saved.substring(1), 'tail');
    eq(head + '!', saved, 'head');
    eq(middle, saved.substr(1, length - 2), 'middle');
    eq(tail.slice(1), saved.slice(2), 'nested view');
    // Appends can transfer ownership of spare units. Prior strings and their
    // views must remain unchanged, including after widening and flattening.
    var grown = source + '?';
    var widened = grown + '\u4e2d';
    var doubled = tail + tail;
    eq(source, saved, 'source survives');
    eq(tail + '?', saved.slice(1) + '?', 'tail survives');
    eq(doubled.slice(tail.length), tail, 'self append');
    eq(widened.slice(0, length), saved, 'wide append');
    eq(widened.charCodeAt(length + 1), 0x4e2d, 'wide suffix');
    eq(Object(tail).length, length - 1, 'boxed length');
    eq(Object(tail)[0], saved[1], 'boxed index');
}

var latin = String.fromCharCode(0xe9, 0xff, 0x61, 0xe9, 0x62, 0xff, 0x63);
var latinSlice = latin.slice(1, 6);
eq(latinSlice, '\u00ffa\u00e9b\u00ff', 'Latin-1 contents');
eq(latinSlice.toUpperCase(), '\u0178A\u00c9B\u0178', 'Latin-1 flags');
eq(latinSlice + '\u4e2d', '\u00ffa\u00e9b\u00ff\u4e2d', 'Latin-1 widening');
var mixed = '\u4e2d' + latin + '\ud800';
eq(mixed.slice(1, 8), latin, 'wide-to-narrow slice');
eq(mixed.slice(1, 8).charCodeAt(5), 0xff, 'narrowed contents');

// UTF-16 views may share the same physical allocation bucket too. Include
// unpaired surrogates, nested nonzero offsets, and an owner with spare units.
var wideUnits = '\u4e2d\ud800\u6587\udc00\uffff\u4e2d\u6587\u4e2d\u6587\ud800\udc00\u4e2d\u6587\uffff\u4e2d\u6587\u4e2d';
for (var n = 3; n <= 17; n++) {
    var wideSource = wideUnits.slice(0, n - 1) + '\u4e2d';
    var wideSaved = wideSource;
    var wideTail = wideSource.slice(1);
    var wideHead = wideSource.slice(0, n - 1);
    var wideMiddle = wideSource.slice(1, n - 1);
    var wideGrown = wideSource + '\u6587';
    for (var u = 0; u < n - 1; u++) {
        eq(wideTail.charCodeAt(u), wideSaved.charCodeAt(u + 1), 'wide tail unit');
        eq(wideHead.charCodeAt(u), wideSaved.charCodeAt(u), 'wide head unit');
    }
    eq(wideMiddle, wideTail.slice(0, n - 2), 'wide nested view');
    eq(wideGrown.slice(0, n), wideSaved, 'wide owner append');
    eq(wideTail + wideTail, wideSaved.slice(1) + wideSaved.slice(1), 'wide alias append');
    eq(wideSource, wideSaved, 'wide owner survives');
}
var narrowFromWide = ('\u4e2d' + latin).slice(1);
eq(narrowFromWide, latin, 'small wide backing narrows');
eq(narrowFromWide.toUpperCase(), latin.toUpperCase(), 'narrowed Latin-1 flags');
print('small string slices ok');
