var standaloneGlobal = 3;
let standaloneLexical = 5;
function standaloneFactory(value) {
    return function standaloneAdd(n) { return value + n + standaloneLexical; };
}
var standaloneAdd = standaloneFactory(7);
if (standaloneAdd(1) !== 13 || standaloneAdd(2) !== 14 || standaloneAdd(3) !== 15) throw Error('closure');
if (globalThis.standaloneGlobal !== 3 || globalThis.standaloneLexical !== undefined) throw Error('global bindings');
if (!standaloneFactory.toString().includes('standaloneFactory(value)')) throw Error('source text');
var standaloneEval = globalThis.eval;
var standaloneFunction = globalThis.Function;
if (typeof standaloneEval === 'function' && typeof standaloneFunction === 'function') {
    if (standaloneEval('standaloneGlobal + standaloneLexical') !== 8) throw Error('eval globals');
    if (standaloneFunction('return standaloneGlobal')() !== 3) throw Error('Function globals');
}
Promise.resolve(17).then(function (n) { print('job ' + n); });
print('standalone shell ok');
