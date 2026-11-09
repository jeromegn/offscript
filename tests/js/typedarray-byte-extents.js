// A fixed byte view must remain completely in bounds, even if the addressed
// byte still exists after a resize. It recovers when the buffer grows back.
function same(actual, expected, label) {
    if (!Object.is(actual, expected)) throw new Error(label + ': ' + String(actual));
}
function read(view, index) { return view[+index]; }
function write(view, index, value) { view[+index] = +value; }
for (var Kind of [Uint8Array, Int8Array, Uint8ClampedArray]) {
    var buffer = new ArrayBuffer(16, {maxByteLength: 32});
    var view = new Kind(buffer, 8, 8), alias = new Uint8Array(buffer);
    for (var i = 0; i < 8; i++) write(view, i, i + 1);
    same(alias[8], 1, 'offset alias'); same(alias[15], 8, 'end alias');
    for (var size of [16, 15, 9, 8, 7, 0, 16, 32]) {
        buffer.resize(size);
        var valid = size >= 16;
        for (var j = 0; j < 8; j++) {
            write(view, j, 50 + j);
            same(read(view, j), valid ? 50 + j : undefined, 'fixed extent');
        }
        if (size > 8 && !valid) same(new Uint8Array(buffer)[8], 50, 'out of bounds store ignored');
        same(read(view, -1), undefined, 'negative index');
        same(read(view, 8), undefined, 'end index');
        same(read(view, 0.5), undefined, 'fractional index');
    }
    buffer.transfer();
    write(view, 0, 99); same(read(view, 0), undefined, 'detached');
    var end = new Kind(new ArrayBuffer(8), 8, 0);
    write(end, 0, 99); same(read(end, 0), undefined, 'empty end view');
}
