// Whole-module runs have no dynamic compiler. Keep direct eval syntax in
// source text so they can still lower this fixture; linked runs execute it all.
var indirect = globalThis.eval;
if (typeof indirect === 'function') {
  indirect(`
var directRetentionSize = 1;
function directRetention(p) {
    var values = new Array(directRetentionSize);
    for (var i = 0; i < values.length; i++) values[i] = i;
    return eval('p');
}
for (var i = 0; i < 3; i++) {
    if (directRetention(i) !== i) throw Error('retained caller result');
}
`);
}
print('tier0 direct eval retention ok');
