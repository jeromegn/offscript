function eq(actual, expected, message) {
    if (actual !== expected) throw new Error('string-copy-ranges: ' + message);
}

var lengths = [1, 4, 5, 8, 15, 16, 17, 31, 32, 63, 128];
var units = ['a', '\u00e9', '\u4e2d', '\ud800'];
for (var u = 0; u < units.length; u++) {
    for (var k = 0; k < lengths.length; k++) {
        var n = lengths[k];
        var source = units[u].repeat(n + 9);
        var piece = source.slice(3, n + 3);
        var doubled = piece + piece;
        eq(doubled.length, n * 2, 'same-width length');
        for (var j = 0; j < n * 2; j++) eq(doubled.charCodeAt(j), units[u].charCodeAt(0), 'same-width contents');

        var mixed = '中' + piece + '\u00e9';
        eq(mixed.length, n + 2, 'mixed length');
        eq(mixed.charCodeAt(0), 0x4e2d, 'mixed prefix');
        eq(mixed.charCodeAt(n + 1), 0xe9, 'mixed suffix');
        for (var j = 1; j <= n; j++) eq(mixed.charCodeAt(j), units[u].charCodeAt(0), 'mixed contents');
        eq(source.length, n + 9, 'source survives');
        eq(piece.length, n, 'slice survives');

        var joined = [piece, piece, piece].join('!');
        eq(joined.length, n * 3 + 2, 'join length');
        eq(joined.charCodeAt(n), 33, 'join separator');
        eq(joined.slice(n + 1, n * 2 + 1), piece, 'join range');
    }
}

// Owned append buffers and ropes may share inputs with the destination.
var owned = 'x'.repeat(80) + 'y';
var saved = owned;
var suffix = owned.slice(1, 17);
owned += suffix;
eq(saved.length, 81, 'prior owner length');
eq(saved.charCodeAt(80), 121, 'prior owner contents');
eq(owned.slice(81), suffix, 'append shared slice');
var rope = 'left'.repeat(40) + '中'.repeat(200);
eq((rope + rope).slice(rope.length), rope, 'rope copy');
print('string copy ranges ok');
