// Convert only some of the fixed-size literals. When the arena recycles a
// region, the same address and length may now name different text.
var convert;
if (typeof globalThis.eval === 'function') {
    var indirect = globalThis.eval;
    var tail = 'x'.repeat(190);
    for (var i = 0; i < 4000; i++) {
        var text = 'lit' + String(100000 + i) + tail;
        convert = ((i * 2654435761) >>> 0) % 11 === 0;
        var actual = indirect('var q = "' + text + '"; if (convert) q.split("|")[0];');
        if (convert && actual !== text) throw Error('stale literal at ' + i);
    }
}
console.log('ok');
