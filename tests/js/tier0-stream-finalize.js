(function(seed) {
    if (read() !== undefined || choose() !== 2) throw new Error('forward hoist');
    function choose() { return 1; }
    function choose() { return 2; }
    var saved = () => later;
    var later = seed;
    function read() { return later; }
    var result = '';
    var keys = { 'a long static property spelling': 3, '\u00e9': 4, '\uD800': 5 };
    if (keys['a long static property spelling'] + keys['\u00e9'] + keys['\uD800'] !== 12) throw new Error('static name union');
    for (var i = 0; i < 3; i++) {
        try {
            if (i === 1) continue;
            result += /x/.test('x') ? `v${i}` : 'bad';
        } finally { result += '!'; }
    }
    if (result !== 'v0!!v2!') throw new Error('relocated branches and literals');
    var before = false;
    try { lexical; } catch (error) { before = error instanceof ReferenceError; }
    let lexical = 8;
    if (!before || saved() !== 7) throw new Error('whole-list bindings');
    globalThis.streamFinalClass = class {
        value = fieldLater;
        method() { return lexical; }
    };
    var fieldLater = 19;
    globalThis.streamFinalClosure = () => later + lexical;
    return;
    function neverCalled() { throw new Error('unreachable'); }
})(7);
if (new streamFinalClass().value !== 19 || new streamFinalClass().method() !== 8
    || streamFinalClosure() !== 15) throw new Error('retained forward captures');
print('stream finalize ok');
