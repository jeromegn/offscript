// Differently typed views must keep aliasing when the buffer starts with
// byte, 32-bit or 64-bit GC storage. Numeric and boxed access paths agree.
function check(actual, expected, label) {
    if (!Object.is(actual, expected)) throw new Error(label + ': ' + actual);
}
function read(a, i) { return a[+i]; }
function write(a, i, value) { a[+i] = value; }
function numberWrite(a, i, value) { a[+i] = +value; }
for (var Owner of [Uint8Array, Int32Array, Float32Array, Float64Array]) {
    for (var Kind of [Uint8Array, Int8Array, Uint8ClampedArray, Int16Array,
                      Uint16Array, Int32Array, Uint32Array, Float32Array, Float64Array]) {
        var owner = new Owner(64);
        var view = new Kind(owner.buffer, 8, 4);
        var bytes = new Uint8Array(owner.buffer);
        write(view, 0, 17);
        numberWrite(view, 1, -0);
        check(read(view, -0), 17, 'first value');
        check(read(view, 1), Kind === Float32Array || Kind === Float64Array ? -0 : 0, 'zero');
        check(read(view, 4), undefined, 'past end');
        numberWrite(view, 4, 123);
        check(read(view, 4), undefined, 'past-end write');
        var at = 8 + 2 * Kind.BYTES_PER_ELEMENT;
        // All-one bits represent NaN in floating formats and the maximal
        // unsigned value or -1 in integer formats.
        for (var j = 0; j < Kind.BYTES_PER_ELEMENT; j++) bytes[at + j] = 255;
        var expected = Kind === Float32Array || Kind === Float64Array ? NaN :
            Kind === Int8Array || Kind === Int16Array || Kind === Int32Array ? -1 :
            Math.pow(2, 8 * Kind.BYTES_PER_ELEMENT) - 1;
        check(read(view, 2), expected, 'aliased bytes');
        write(view, 2, 0);
        for (var j = 0; j < Kind.BYTES_PER_ELEMENT; j++) check(bytes[at + j], 0, 'aliased store');
        numberWrite(view, 3, 42);
        check(read(view, 3), 42, 'last value');
        check(read(view, 0), 17, 'first survives storage conversion');
    }
}
