function checkLinkState(actual, expected) {
    if (actual !== expected) throw new Error(String(actual) + ' != ' + String(expected));
}

if (typeof globalThis.eval === 'function') {
    var linkEval = globalThis.eval;
    var linkClosures = [];
    // Each unit extends the canonical name table and interpreter directory.
    // Earlier closures must keep their lexical environment and source text.
    for (var linkIndex = 0; linkIndex < 48; linkIndex++) {
        var linkSource = 'let value = ' + linkIndex + '; ' +
            'var linkObject' + linkIndex + ' = { key' + linkIndex + ': value }; ' +
            '(function readLinkedValue() { return value; })';
        linkClosures.push(linkEval(linkSource));
    }
    for (var linkIndex = 0; linkIndex < linkClosures.length; linkIndex++) {
        checkLinkState(linkClosures[linkIndex](), linkIndex);
        checkLinkState(linkClosures[linkIndex](), linkIndex);
        checkLinkState(linkClosures[linkIndex](), linkIndex);
        checkLinkState(linkClosures[linkIndex].toString(),
            'function readLinkedValue() { return value; }');
        checkLinkState(linkEval('linkObject' + linkIndex + '.key' + linkIndex), linkIndex);
    }
    // Throwing strict units must leave later sloppy units and older functions
    // usable, including after lazy native compilation updates the directory.
    try { linkEval('"use strict"; throw 71;'); }
    catch (error) { checkLinkState(error, 71); }
    checkLinkState(linkEval('linkSloppyCreated = 29'), 29);
    checkLinkState(delete globalThis.linkSloppyCreated, true);
    checkLinkState(linkClosures[0](), 0);
    checkLinkState(linkClosures[47](), 47);
}
print('linked global state');
