(function(seed) {
    var outside = seed;
    var parameter = 900;
    function add(parameter) { return parameter + outside; }
    var shorthand = 4;
    var key = 'computed';
    var plain = {empty: {}, shorthand, 'quoted key': 3, 2: 8,
        [key]: [1, 2], nested: {value: outside}, ...{spread: 6}};
    var holder = {run: function(parameter) { return parameter + outside; }};
    var siblings = {read: function() { return outside; },
        apply: function(value) { 'use strict'; return value * outside; }};
    var pair = [function(value) { return value + outside; }, function() { return outside - 1; }];
    var siblingNames = [function() { return 1; }, function() { return 2; }];
    if (plain.shorthand !== 4 || plain['quoted key'] !== 3 || plain[2] !== 8
        || plain.computed[1] !== 2 || plain.nested.value !== 7 || plain.spread !== 6)
        throw new Error('flat object values');
    if (Object.keys(plain).join(',') !== '2,empty,shorthand,quoted key,computed,nested,spread')
        throw new Error('flat object ordering');
    outside = 10;
    for (var i = 0; i < 5; i++) {
        if (add(i) !== i + 10 || holder.run(i) !== i + 10 || parameter !== 900)
            throw new Error('parameter and enclosing captures');
        if (siblings.read() !== 10 || siblings.apply(i) !== i * 10
            || pair[0](i) !== i + 10 || pair[1]() !== 9 || siblingNames[1]() !== 2)
            throw new Error('sibling leaf captures');
    }
    var proto = {inherited: 12};
    var general = {__proto__: proto, get value() { return outside; }};
    if (general.inherited !== 12 || general.value !== 10) throw new Error('general object');
    var control = {'\u0000': 1, '\u007f': 2, '\uD800': 3, '\u00E9': 4, a: 5};
    if (control['\u0000'] !== 1 || control['\u007f'] !== 2 || control['\uD800'] !== 3
        || control['\u00E9'] !== 4 || control.a !== 5) throw new Error('compact name union');
    var pairs = {'': 0, aa: 1, ab: 2, ba: 3, '\u0000a': 4, 'a\u0000': 5,
        '\u007f\u007f': 6, '\u00e9': 7, '\uD800': 8};
    if (pairs.aa !== 1 || pairs.ab !== 2 || pairs.ba !== 3 || pairs['\u0000a'] !== 4
        || pairs['a\u0000'] !== 5 || pairs['\u007f\u007f'] !== 6 || pairs['\u00e9'] !== 7
        || pairs['\uD800'] !== 8 || Object.keys(pairs).join('|') !== '|aa|ab|ba|\u0000a|a\u0000|\u007f\u007f|\u00e9|\uD800')
        throw new Error('two-byte name union and ordering');
    class First { #value = outside; read() { return this.#value; } }
    class Second { static value = outside + 1; read() { return outside + 2; } }
    if (new First().read() !== 10 || Second.value !== 11 || new Second().read() !== 12)
        throw new Error('statement catalog state');
})(7);
print('stream flat objects ok');
