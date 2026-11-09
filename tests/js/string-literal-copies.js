function eq(actual, expected, label) {
    if (actual !== expected) throw new Error('literal copies: ' + label);
}
var literals = [
    'abcdefghijk', 'abcdefghijkl', 'abcdefghijklm',
    'String for key ', ' in leaf node',
    '\u00e9\u00ffabcdefghijklm', '\u4e2d\u6587abcdefghijklm',
    'abcdefghijklm\ud800', '\udc00abcdefghijklm',
    'abcdefghijklmnopqrstuvwxyz0123456789abcdefghijklmnopqrstuvwxyz0123456789',
    'abcdefghijklmnopqrstuvwxyz0123456789abcdefghijklmnopqrstuvwxyz0123456789abcdefghijklmnopqrstuvwxyz0123456789abcdefghijklmnopqrstuvwxyz0123456789'
];
for (var round = 0; round < 40; round++) {
    for (var i = 0; i < literals.length; i++) {
        var literal = literals[i];
        var suffix = String.fromCharCode(round % 128) + '\u00ff';
        var result = literal + suffix;
        eq(result.length, literal.length + 2, 'length');
        for (var k = 0; k < literal.length; k++) {
            eq(result.charCodeAt(k), literal.charCodeAt(k), 'copied unit');
        }
        eq(result.slice(literal.length), suffix, 'suffix');
        eq((literal + '\u4e2d').slice(0, literal.length), literal, 'widened copy');
        eq(('\u4e2d' + literal).slice(1), literal, 'wide destination');
        eq(result + result, (literal + suffix) + (literal + suffix), 'alias append');
    }
}
// Linked dynamic units relocate their literal data. Exercise many units with
// differently sized prefixes at equal local addresses before relocation.
if (typeof Function === 'function') {
    var dynamicAvailable = false;
    try { dynamicAvailable = Function('return 1')() === 1; } catch (e) {}
    if (dynamicAvailable) {
        for (var n = 0; n < 160; n++) {
            var text = 'literal number ' + n + ': abcdefghijklmnop';
            var copy = Function('suffix', 'return ' + JSON.stringify(text) + ' + suffix');
            for (var j = 0; j < 3; j++) eq(copy('!'), text + '!', 'dynamic copy');
        }
    }
}
print('literal copies ok');
