// The possible eval keeps global names on the general scope lookup path.
if (false) eval('');
var independentSkippedGlobal = 61;
function independentSkippedRead() {
    let independentCapturedLexical = 1;
    function retainLexical() { return independentCapturedLexical; }
    return independentSkippedGlobal + retainLexical();
}
function independentSkippedTypeof() {
    let independentCapturedTypeof = 1;
    function retainTypeof() { return independentCapturedTypeof; }
    retainTypeof();
    return typeof independentSkippedGlobal;
}
if (independentSkippedRead() !== 62) throw Error('skipped environment read');
if (independentSkippedTypeof() !== 'number') throw Error('skipped environment typeof');
independentSkippedGlobal = 67;
if (independentSkippedRead() !== 68) throw Error('skipped environment mutation');
print('independent skipped environments passed');
