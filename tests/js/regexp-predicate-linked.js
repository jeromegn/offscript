// A linked module can contain both value calls and branch-only uses. The
// method's exact JS return value must survive even when other sites use plans.
const linkedPattern = /[!]/;
function linkedValue(text) {
    return linkedPattern.test(text);
}
function linkedClean(text) {
    if (text.length === 0 || linkedPattern.test(text) === false) return text;
    return 'match';
}
function linkedCheck(ok) {
    if (!ok) throw new Error('unexpected RegExp result');
}
function exerciseLinked() {
    for (let i = 0; i < 40; i++) {
        linkedCheck(linkedClean('plain') === 'plain');
        linkedCheck(linkedClean('hello!') === 'match');
    }
    const test = RegExp.prototype.test;
    const token = {};
    RegExp.prototype.test = function () { return token; };
    linkedCheck(linkedValue('plain') === token && linkedClean('plain') === 'match');
    RegExp.prototype.test = test;
    linkedCheck(linkedValue('plain') === false && linkedClean('plain') === 'plain');

    // Dynamic compilation can recycle literal storage. Same-sized subjects
    // from separate compilations must keep their own result.
    const indirect = globalThis.eval;
    if (typeof indirect === 'function') {
        for (let i = 100; i < 260; i++) {
            const key = (i % 2 ? '!' : '_') + i;
            const text = indirect('"' + key + '"');
            linkedCheck(linkedClean(text) === (i % 2 ? 'match' : key));
        }
        indirect('RegExp.prototype.test = function () { return false; }');
        linkedCheck(linkedClean('hello!') === 'hello!');
        RegExp.prototype.test = test;
        linkedCheck(linkedClean('hello!') === 'match');
    }
    console.log('linked regexp predicates ok');
}
exerciseLinked();
