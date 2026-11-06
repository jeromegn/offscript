var rootEval = globalThis.eval;
if (typeof rootEval === 'function') {
function rootCheck(value, expected, label) {
    if (value !== expected) throw Error(label + ': ' + value);
}
rootCheck(rootEval('var rootGlobal = 3; function rootRead() { return rootGlobal; } rootRead();'), 3, 'declaration');
rootCheck(rootRead(), 3, 'global capture');
rootCheck(rootEval('let rootLexical = 8; function rootLexicalRead() { return rootLexical; } rootLexicalRead'), rootLexicalRead, 'function completion');
rootCheck(rootLexicalRead(), 8, 'lexical capture');
rootCheck(rootEval('"use strict"; var rootPrivate = 9; rootPrivate;'), 9, 'strict var');
rootCheck(typeof rootPrivate, 'undefined', 'strict privacy');
rootCheck(rootEval('1; var rootEmpty;'), 1, 'empty completion');
rootCheck(rootEval('2; if (true) { 7; }'), 7, 'branch completion');
rootCheck(rootEval('3; try { throw 0; } catch (_) { 11; } finally { 12; }'), 11, 'finally completion');
rootCheck(rootEval('rootEval("4; var rootNested;"); 5;'), 5, 'nested completion');
try { rootEval('throw 6'); } catch (value) { rootCheck(value, 6, 'throw'); }
rootCheck(rootEval('rootGlobal + 1'), 4, 'after throw');
rootCheck(rootEval('delete rootGlobal'), true, 'configurable var');
rootCheck(rootEval('delete rootRead'), true, 'configurable function');
var rootRegex = rootEval('(function () { return /a/g; })');
rootCheck(rootRegex() === rootRegex(), false, 'fresh regexp');
rootCheck(rootRegex().test('a'), true, 'regexp value');
}
print('tier0 eval roots ok');
