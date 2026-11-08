function literalCheck(actual, expected) {
    if (!Object.is(actual, expected)) throw new Error(String(actual) + ' != ' + String(expected));
}
if (typeof eval === 'function' && typeof Function === 'function') {
    var literalEval = eval;
    var regexFactory = literalEval('(function(seed) { return () => { var a = /a+/g, b = /a+/g; a.lastIndex = seed; return [a, b, /[\\u{1f600}]/u]; }; })');
    for (var i = 0; i < 8; i++) {
        var regexRead = regexFactory(i);
        var regexA = regexRead(), regexB = regexRead();
        literalCheck(regexA[0].lastIndex, i);
        literalCheck(regexA[1].lastIndex, 0);
        literalCheck(regexA[0] === regexA[1], false);
        literalCheck(regexA[0] === regexB[0], false);
        literalCheck(regexA[2].test('😀'), true);
    }
    var templateFactory = literalEval('(function(seed) { return (tag) => tag`line\\n${seed}end`; })');
    var templatePrevious;
    function templateTag(strings, value) {
        if (templatePrevious) literalCheck(strings, templatePrevious);
        templatePrevious = strings;
        literalCheck(strings[0], 'line\n');
        literalCheck(strings.raw[0], 'line\\n');
        literalCheck(strings[1], 'end');
        literalCheck(Object.isFrozen(strings), true);
        literalCheck(Object.isFrozen(strings.raw), true);
        return value;
    }
    for (var i = 0; i < 8; i++) literalCheck(templateFactory(i)(templateTag), i);
    // A different eval source owns another template site.
    var otherTemplate = literalEval('/* other source */ (function(seed) { return (tag) => tag`line\\n${seed}end`; })');
    literalCheck(otherTemplate(1)((strings) => strings === templatePrevious), false);
    var invalidCooked = literalEval('(tag) => tag`\\unicode`');
    for (var i = 0; i < 8; i++) invalidCooked((strings) => {
        literalCheck(strings[0], undefined);
        literalCheck(strings.raw[0], '\\unicode');
    });
    var twoSites = literalEval('(tag) => [tag`same`, tag`same`]');
    var sitesBefore;
    for (var i = 0; i < 8; i++) {
        var sites = twoSites((strings) => strings);
        literalCheck(sites[0] === sites[1], false);
        if (sitesBefore) {
            literalCheck(sites[0], sitesBefore[0]);
            literalCheck(sites[1], sitesBefore[1]);
        }
        sitesBefore = sites;
    }
    var parameters = literalEval('(tag, first = tag`parameter`, pattern = /p/g) => [first, tag`body`, pattern, /b/y]');
    for (var i = 0; i < 8; i++) {
        var parameterSites = parameters((strings) => strings[0]);
        literalCheck(parameterSites[0], 'parameter');
        literalCheck(parameterSites[1], 'body');
        literalCheck(parameterSites[2].source, 'p');
        literalCheck(parameterSites[2].flags, 'g');
        literalCheck(parameterSites[3].source, 'b');
        literalCheck(parameterSites[3].flags, 'y');
    }
    var order = [];
    var nested = literalEval('(obj, value) => obj.tag`outer${obj.tag`inner${value}`}tail`');
    var receiver = { tag: function(strings, value) { literalCheck(this, receiver); order.push(strings[0]); return value + 1; } };
    for (var i = 0; i < 8; i++) literalCheck(nested(receiver, i), i + 2);
    literalCheck(order.join(','), Array(8).fill('inner,outer').join(','));
    // Direct eval retains caller captures alongside both literal helper kinds.
    var directLiteral = new Function('seed', 'return eval("() => /z/g.test(\'z\') ? ((tag) => tag`x${seed}`) : null");');
    for (var i = 0; i < 8; i++) literalCheck(directLiteral(i)()((strings, value) => value), i);
}
print('oxc tiered eval literals ok');
