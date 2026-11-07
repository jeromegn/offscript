// Whole-module artifacts do not expose dynamic compilation.
if (typeof globalThis.eval === 'function') {
    function leafCheck(actual, expected) {
        if (actual !== expected) throw new Error(String(actual) + ' != ' + String(expected));
    }
    var leafIndirect = globalThis.eval;
    leafCheck(leafIndirect('var leafGlobal = 3; let local = 4; leafGlobal + local'), 7);
    leafCheck(typeof local, 'undefined');
    leafCheck(Object.getOwnPropertyDescriptor(globalThis, 'leafGlobal').configurable, true);
    leafCheck(delete globalThis.leafGlobal, true);
    leafCheck(leafIndirect('"use strict"; var leafPrivate = 7; leafPrivate'), 7);
    leafCheck(typeof leafPrivate, 'undefined');
    leafCheck(leafIndirect('1; try { 2; } finally { 3; }'), 2);
    leafCheck(leafIndirect('var n = 0; for (let i = 0; i < 4; i++) n += i; n'), 6);
    leafCheck(delete globalThis.n, true);
    leafCheck(leafIndirect('({ method() { return 11; } }).method()'), 11);
    leafCheck(leafIndirect('({ get value() { return 13; } }).value'), 13);
    // Text resembling callable syntax may conservatively use the general path.
    leafCheck(leafIndirect('/* function class => */ 12'), 12);
    leafCheck(leafIndirect('"class"'), 'class');
    var leafCaller = new Function('x', `
        let local = x;
        leafCheck(eval('local += 2'), x + 2);
        leafCheck(eval('var added = local * 3; added'), (x + 2) * 3);
        leafCheck(added, (x + 2) * 3);
        leafCheck(eval('"use strict"; var hidden = 8; hidden'), 8);
        leafCheck(typeof hidden, 'undefined');
        leafCheck(eval('arguments[0]'), x);
        try { eval('var local;'); throw new Error('missing lexical conflict'); }
        catch (error) { leafCheck(error.name, 'SyntaxError'); }
        try { eval('throw 19'); } catch (error) { leafCheck(error, 19); }
        leafCheck(eval('this.value'), 23);
        with ({ local: 31 }) { leafCheck(eval('local'), 31); }
        return local;
    `);
    leafCheck(leafCaller.call({value: 23}, 5), 7);
    leafCheck(leafCaller.call({value: 23}, 6), 8);
    var leafStrict = new Function('"use strict"; eval("var privateVar = 3"); return typeof privateVar;');
    leafCheck(leafStrict(), 'undefined');
    var leafTarget = new Function('return eval("new.target");');
    leafCheck(leafTarget(), undefined);
    leafCheck(new leafTarget(), leafTarget);
    // Nested eval restores the active caller environment after both exits.
    var leafNested = new Function('x', 'return eval("eval(\'x += 1\'); x")');
    leafCheck(leafNested(8), 9);
    var leafObject = new Function("return ({ method() { return eval('super.toString.call(this)'); } });")();
    leafCheck(leafObject.method(), '[object Object]');
}
print('oxc tiered leaf eval ok');
