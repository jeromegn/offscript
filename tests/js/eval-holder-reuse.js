// Dynamic units reuse their read sites. A deep inherited data property
// or accessor must not supply a different name at a recycled address.
var wide = { found: 'wide' };
for (var i = 0; i < 80; i++) wide['key' + i] = i;
var deep = Object.create(wide);
deep.first = 'first';
deep.value = 'deep';
var getters = 0;
Object.defineProperty(deep, 'entry', {
    configurable: true, get: function () { getters++; return 'tag'; }
});
var leaf = Object.create(Object.create(Object.create(deep)));
leaf.own = 1;

// Keep the source size and data layout fixed but force a new compilation.
var serial = 0;
function phase(name, expected) {
    for (var i = 0; i < 600; i++, serial++) {
        var pad = '';
        for (var bit = 0; bit < 12; bit++) pad += (serial >> bit) & 1 ? ' ' : '\t';
        var read = new Function('o', 'return o.' + name + pad);
        for (var call = 0; call < 4; call++) {
            var actual = read(leaf);
            if (actual !== expected) throw Error(name + ' returned ' + actual);
        }
    }
}
// The dynamic compiler test runs these cases with forced reclamation.
if (typeof globalThis.eval === 'function') {
    phase('value', 'deep');
    phase('found', 'wide');
    phase('entry', 'tag');
    var before = getters;
    phase('found', 'wide');
    if (getters !== before) throw Error('wrong getter');
}
console.log('ok');
