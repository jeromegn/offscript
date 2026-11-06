var activeRootEval = globalThis.eval;
if (typeof activeRootEval === 'function') {
function activeRootReenter(count) {
    for (var i = 0; i < count; i++) activeRootEval('var activeRootTick = ' + i + '; activeRootTick;');
}
var activeRootSource = '(activeRootReenter(120), function (x) { return x + 1; })';
var activeRootClosure = activeRootEval(activeRootSource);
if (activeRootClosure(4) !== 5 || activeRootClosure(5) !== 6 || activeRootClosure(6) !== 7) throw Error('active root namespace');
if (activeRootClosure.toString() !== 'function (x) { return x + 1; }') throw Error('active root source');
}
print('tier0 eval active root ok');
