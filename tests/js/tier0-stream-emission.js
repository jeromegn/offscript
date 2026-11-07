(function(seed, seed) {
    var first = read();
    var value = seed;
    function read() { return value; }
    function duplicate() { return -1; }
    function duplicate() { return 9; }
    if (first !== undefined || read() !== 7 || duplicate() !== 9) throw new Error('hoists');
    var escaped = function() { return value + later; };
    var later = 3;
    value += 2;
    var tdz = false;
    try { lexical; } catch (error) { tdz = error instanceof ReferenceError; }
    if (!tdz) throw new Error('whole-list lexical TDZ');
    let lexical = 4;
    const arrow = () => lexical + value;
    var total = 0;
    for (let i = 0; i < 4; i++) {
        try { if (i === 2) continue; total += i; }
        finally { total++; }
    }
    var caught = '';
    try { throw 'ok'; } catch (error) { caught = error; }
    if (escaped() !== 12 || arrow() !== 13 || total !== 8 || caught !== 'ok') throw new Error('scope or cleanup');
    if (arguments[0] !== 1 || arguments[1] !== 7) throw new Error('duplicate parameters');
    arguments[1] = 8;
    if (seed !== 8) throw new Error('mapped duplicate parameters');
    class Box {
        #x = lexical;
        constructor(value) { this.value = value; }
        get() { return this.#x + this.value; }
        static label = 9;
    }
    if (new Box(8).get() !== 12 || Box.label !== 9 || Box.length !== 1) throw new Error('class links');
    var names = [];
    var object = { get longPropertyName() { return value; }, method() { return lexical; } };
    names.push(object.longPropertyName, object.method());
    if (names.join(',') !== '9,4') throw new Error('methods');
    var EscapingBox = class { value = fieldOnly; };
    globalThis.streamEscapedClass = EscapingBox;
    var fieldOnly = 19;
    print('stream emission ' + escaped() + ' ' + arrow() + ' ' + total);
})(1, 7);
if (new globalThis.streamEscapedClass().value !== 19) throw new Error('delayed field capture after return');
var streamGlobal = globalRead();
function globalRead() { return 11; }
if (streamGlobal !== 11) throw new Error('global hoist');
