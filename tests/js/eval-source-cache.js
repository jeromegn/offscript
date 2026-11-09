// The whole-module runner has no dynamic compiler. Keep direct eval in text;
// linked eager/tiered callers exercise the actual cache and scope protocol.
var sourceCacheEval = globalThis.eval;
if (typeof sourceCacheEval === 'function') {
    sourceCacheEval(String.raw`
    function sourceCacheCheck(value, expected, label) {
        if (value !== expected) throw Error(label);
    }
    var sourceCacheShapes = [
        '', '/*\0*/', '/*é*/', '/*Ã©*/', '/*日本語😀*/',
        '/*' + 'x'.repeat(8191) + '😀*/',
        '/*' + '日本語😀'.repeat(2048) + '*/'
    ];
    for (var shape = 0; shape < sourceCacheShapes.length; shape++) {
        var prefix = sourceCacheShapes[shape];
        var objectText = prefix + '({value:"é日本語😀", count:0})';
        var lastObject;
        var lastFunction;
        for (var repeat = 0; repeat < 3; repeat++) {
            var object = (0, eval)(objectText);
            sourceCacheCheck(object.value, 'é日本語😀', 'cached Unicode expression');
            sourceCacheCheck(object.count, 0, 'fresh object state');
            if (object === lastObject) throw Error('fresh object identity');
            object.count = 9;
            lastObject = object;
            var body = prefix + 'return 値 + "é😀";';
            var made = Function('値', body);
            sourceCacheCheck(made('日本語'), '日本語é😀', 'cached Function');
            sourceCacheCheck(made.toString(), 'function anonymous(値\n) {\n' + body + '\n}', 'cached source');
            if (made === lastFunction) throw Error('fresh Function identity');
            lastFunction = made;
        }
    }
    function sourceCacheCaller(value) {
        var local = value;
        return eval('(function (add) { local += add; return local; })');
    }
    var sourceCacheLeft = sourceCacheCaller(3);
    var sourceCacheRight = sourceCacheCaller(20);
    sourceCacheCheck(sourceCacheLeft(2), 5, 'first caller scope');
    sourceCacheCheck(sourceCacheRight(2), 22, 'second caller scope');
    sourceCacheCheck(sourceCacheLeft(2), 7, 'escaped caller mutation');
    function sourceCacheSloppy() { return eval('(function () { return this; })')(); }
    function sourceCacheStrict() { 'use strict'; return eval('(function () { return this; })')(); }
    for (var context = 0; context < 3; context++) {
        sourceCacheCheck(sourceCacheSloppy(), globalThis, 'sloppy caller flag');
        sourceCacheCheck(sourceCacheStrict(), undefined, 'strict caller flag');
    }
    function sourceCacheKinds() {
        var sourceCacheOnlyLocal = 42;
        sourceCacheCheck(eval('typeof sourceCacheOnlyLocal'), 'number', 'direct kind');
        sourceCacheCheck((0, eval)('typeof sourceCacheOnlyLocal'), 'undefined', 'indirect kind');
    }
    sourceCacheKinds(); sourceCacheKinds();
    // Equal concatenated text, different parameter/body boundary.
    var sourceCacheBodyComment = Function('x', '/*日本語😀*/return x;');
    var sourceCacheParameterComment = Function('x/*日本語😀*/', 'return x;');
    sourceCacheCheck(sourceCacheBodyComment(3), 3, 'body boundary');
    sourceCacheCheck(sourceCacheParameterComment(4), 4, 'parameter boundary');
    sourceCacheCheck(sourceCacheBodyComment.toString(), 'function anonymous(x\n) {\n/*日本語😀*/return x;\n}', 'body boundary source');
    sourceCacheCheck(sourceCacheParameterComment.toString(), 'function anonymous(x/*日本語😀*/\n) {\nreturn x;\n}', 'parameter boundary source');
    // This value-only path accepts raw surrogate units without UTF-8 decoding,
    // even after unrelated units have populated the linked cache.
    var sourceCacheSurrogate = String.fromCharCode(0xd800);
    for (var regexpPass = 0; regexpPass < 3; regexpPass++) {
        sourceCacheCheck((0, eval)('/' + sourceCacheSurrogate + '/').source.charCodeAt(0), 0xd800, 'raw regexp surrogate');
        sourceCacheCheck((0, eval)('/[a/]/g').source, '[a/]', 'regexp character class');
    }
    // Same body/parameters, different constructor kind, in both cache orders.
    var SourceCacheGenerator = (function*() {}).constructor;
    for (var constructorPass = 0; constructorPass < 3; constructorPass++) {
        sourceCacheCheck(Function('x', 'return x + 1')(8), 9, 'ordinary kind');
        sourceCacheCheck(SourceCacheGenerator('x', 'return x + 1')(8).next().value, 9, 'generator kind');
        sourceCacheCheck(SourceCacheGenerator('y', 'return y + 2')(8).next().value, 10, 'generator first');
        sourceCacheCheck(Function('y', 'return y + 2')(8), 10, 'ordinary second');
        var failed = false;
        try { (0, eval)('/*日本語😀*/('); } catch (error) { failed = error instanceof SyntaxError; }
        if (!failed) throw Error('invalid source hit cache');
    }
    `);
}
print('eval source cache ok');
