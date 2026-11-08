(function(seed) {
    var log = [];
    var saved = [];
    var value = seed;
    { let value = 1; saved.push(() => value); log.push(value); }
    { const value = 2; saved.push(() => value); log.push(value); }
    for (let value = 3; value < 5; value++) saved.push(() => value);
    for (let value of [5, 6]) saved.push(() => value);
    for (let value in {a: 1, b: 2}) saved.push(() => value);
    try { throw 7; } catch (value) { saved.push(() => value); }
    try { throw 8; } catch (value) { log.push(value); }
    log.push(value);
    outer: for (var i = 0; i < 3; i++) {
        try {
            if (i === 1) continue outer;
            log.push(i);
            if (i === 2) break outer;
        } finally { log.push('f' + i); }
    }
    { let value = 9; const readBlock = () => value; log.push(readBlock()); }
    { let value = 10; const readOtherBlock = () => value; log.push(readOtherBlock()); }
    if (hoisted() !== 11) throw new Error('grouped function hoist');
    function hoisted() { return 11; }
    function hoisted() { return 11; }
    var pending = () => later;
    var later = 12;
    class First { field = later; method() { return seed; } }
    class Second { #field = value; method() { return this.#field; } }
    var first = new First();
    var second = new Second();
    switch (value) { case 20: { let value = 13; log.push(value); } break; default: throw 0; }
    { let value = 14; log.push(value); }
    if (saved.map(f => f()).join(',') !== '1,2,3,4,5,6,a,b,7') throw new Error('grouped lexical captures');
    if (log.join(',') !== '1,2,8,20,0,f0,f1,2,f2,9,10,13,14') throw new Error('grouped cleanup or bindings');
    if (pending() !== 12 || first.field !== 12 || first.method() !== 20 || second.method() !== 20)
        throw new Error('grouped creators');
    return;
    log.push('unreachable');
})(20);
// Root completion and catch/block environments also cross emitter boundaries.
var rootGroupValue = 15;
{ let rootGroupValue = 16; if (rootGroupValue !== 16) throw 0; }
try { throw 17; } catch (rootGroupValue) { if (rootGroupValue !== 17) throw 0; }
if (rootGroupValue !== 15) throw new Error('grouped root environment');
print('stream emitter groups ok');
