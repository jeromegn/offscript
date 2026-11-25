function check(json, expected) {
    const value = JSON.parse(json);
    if (value !== expected) throw new Error('escaped JSON mismatch: ' + JSON.stringify(json));
}
check('"\\n"', '\n');
check('"\\/"', '/');
check('"\\b\\f"', '\b\f');
check('"\\u0000"', '\0');
check('"\\u007f"', '\x7f');
check('"\\u00ff"', '\xff');
check('"\\u0100"', '\u0100');
check('"\\uD800"', '\uD800');
check('"\\uDC00"', '\uDC00');
check('"\\uD83D\\uDE00"', '😀');
check('"\\tstart plain \\"middle\\" plain end\\r"', '\tstart plain "middle" plain end\r');
check('"café\\n\\u0100\\\\"', 'café\n\u0100\\');
check('"中\\u00e9\\t\\/"', '中é\t/');
const narrowInWide = JSON.parse('["西","a\\u00e9z"]');
if (narrowInWide[1] !== 'aéz') throw new Error('narrow output from wide input');
check('"\\u0061plain' + ' \\n é'.repeat(40) + '"', 'aplain' + ' \n é'.repeat(40));
check('"中' + '\\t\\uDC00 plain'.repeat(40) + '\\n"', '中' + '\t\uDC00 plain'.repeat(40) + '\n');
const large = 'a'.repeat(15000);
const longToken = '"' + large + '\\n' + large + '\\u0100"';
check(('padding ' + longToken + ' trailing').slice(8, 8 + longToken.length), large + '\n' + large + '\u0100');

for (const prefix of ['', '中']) {
    for (const bad of ['\\x', '\\u12x4', '\\u012', '\\u00', '\\v', '\\', '\\n' + '\0', '\\t' + '\n', '\\r' + '\x1f']) {
        const text = '"' + prefix + bad + (bad === '\\' || bad === '\\u00' ? '' : '"');
        let threw = false;
        try { JSON.parse(text); }
        catch (error) { threw = error instanceof SyntaxError; }
        if (!threw) throw new Error('accepted malformed string: ' + JSON.stringify(text));
        check('"\\nrecovered"', '\nrecovered');
    }
}
const object = JSON.parse('{"\\u0100":"\\n","a\\tb":"a\\u00e9z"}');
if (object.Ā !== '\n' || object['a\tb'] !== 'aéz') throw new Error('escaped object members');
