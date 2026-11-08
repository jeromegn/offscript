// Dynamic compilation is absent from ordinary whole-module artifacts.
if (typeof globalThis.eval === 'function' && typeof globalThis.Function === 'function') {
    function shapeCheck(actual, expected) {
        if (actual !== expected) throw new Error(String(actual) + ' !== ' + String(expected));
    }
    var shapeEval = globalThis.eval;
    var shapeArrowText = '(value = 2) => hidden += value';
    var shapeArrow = shapeEval('let hidden = 5; ' + shapeArrowText);
    for (var i = 0; i < 8; i++) shapeCheck(shapeArrow(), 7 + i * 2);
    shapeCheck(shapeArrow.toString(), shapeArrowText);
    shapeCheck(shapeArrow.length, 0);
    shapeCheck(Object.hasOwn(shapeArrow, 'prototype'), false);
    var shapeSecond = shapeEval('let hidden = 5; ' + shapeArrowText);
    shapeCheck(shapeSecond(3), 8);
    shapeCheck(shapeArrow(0), 21);
    var shapeBlock = shapeEval('let hidden = 3; (value) => { hidden += value; return hidden; }');
    for (var i = 0; i < 8; i++) shapeCheck(shapeBlock(2), 5 + i * 2);
    var shapeObject = shapeEval(`let hidden = 10; ({
        delta: 2,
        ['m' + 'ethod'](value = 1) { hidden += value; return hidden + this.delta; },
        get value() { return hidden; },
        set value(next) { hidden = next; }
    })`);
    shapeCheck(shapeObject.method.name, 'method');
    shapeCheck(shapeObject.method.length, 0);
    shapeCheck(Object.hasOwn(shapeObject.method, 'prototype'), false);
    shapeCheck(Object.keys(shapeObject).join(','), 'delta,method,value');
    var shapeDescriptor = Object.getOwnPropertyDescriptor(shapeObject, 'value');
    shapeCheck(shapeDescriptor.get.name, 'get value');
    shapeCheck(shapeDescriptor.set.name, 'set value');
    shapeCheck(shapeObject.method.toString(), "['m' + 'ethod'](value = 1) { hidden += value; return hidden + this.delta; }");
    for (var i = 0; i < 8; i++) {
        shapeObject.value = i;
        shapeCheck(shapeObject.method(), i + 3);
        shapeCheck(shapeObject.value, i + 1);
    }
    var shapeKeyed = shapeEval('let hidden = 0; ({[(() => "run")()]() { return ++hidden; }})');
    for (var i = 0; i < 8; i++) shapeCheck(shapeKeyed.run(), i + 1);
    var shapePair = shapeEval('let hidden = 0; function first() { return ++hidden; } function second() { return hidden; } [first, second]');
    for (var i = 0; i < 8; i++) {
        shapeCheck(shapePair[0](), i + 1);
        shapeCheck(shapePair[1](), i + 1);
    }
    shapeCheck(delete globalThis.first, true);
    shapeCheck(delete globalThis.second, true);
    var shapeCaller = new Function('input', `
        let hidden = input;
        return eval('(value) => { hidden += value; return hidden + arguments[0] + this.delta; }');
    `);
    var shapeCaptured = shapeCaller.call({delta: 7}, 4);
    for (var i = 0; i < 8; i++) shapeCheck(shapeCaptured(2), 17 + i * 2);
    var shapeStrict = new Function('"use strict"; return eval("() => this");');
    var shapeThis = {key: 3};
    var shapeReceiver = shapeStrict.call(shapeThis);
    for (var i = 0; i < 8; i++) shapeCheck(shapeReceiver.call(null), shapeThis);
    var shapeThrow = shapeEval('(value) => { throw value; }');
    for (var i = 0; i < 8; i++) {
        try { shapeThrow(i); throw new Error('missing throw'); }
        catch (error) { shapeCheck(error, i); }
    }
    // Contextual arrows and creation helpers retain the general outliner.
    var shapeTarget = new Function('return eval("() => new.target");');
    var shapeNew = new shapeTarget();
    for (var i = 0; i < 8; i++) shapeCheck(shapeNew(), shapeTarget);
    var shapeDerived = new Function(`return class extends Object {
        constructor() {
            super();
            this.read = eval('() => this');
        }
    }`)();
    var shapeInstance = new shapeDerived();
    for (var i = 0; i < 8; i++) shapeCheck(shapeInstance.read(), shapeInstance);
    var shapeFactory = shapeEval('(value) => (next) => value + next');
    for (var i = 0; i < 8; i++) shapeCheck(shapeFactory(i)(2), i + 2);
    var shapeWith = new Function('with ({hidden: 19}) { return eval("() => hidden"); }');
    var shapeWithClosure = shapeWith();
    for (var i = 0; i < 8; i++) shapeCheck(shapeWithClosure(), 19);
    var shapeSuper = shapeEval('({__proto__: {delta: 13}, method() { return super.delta; }})');
    for (var i = 0; i < 8; i++) shapeCheck(shapeSuper.method(), 13);
    var shapeTargetKey = new Function('return eval("({[new.target]() { return 7; }})");')();
    for (var i = 0; i < 8; i++) shapeCheck(shapeTargetKey.undefined(), 7);
    shapeCheck(shapeTargetKey.undefined.toString(), '[new.target]() { return 7; }');
    var shapeSuperKeyOwner = new Function(`return ({
        __proto__: {key: 'read'},
        create() { return eval('({[super.key]() { return 11; }})'); }
    });`)();
    var shapeSuperKey = shapeSuperKeyOwner.create();
    for (var i = 0; i < 8; i++) shapeCheck(shapeSuperKey.read(), 11);
    shapeCheck(shapeSuperKey.read.toString(), '[super.key]() { return 11; }');
    for (var source of ['() => { "use strict"; var eval; }', '({set value() {}})', '() => super.value']) {
        try { shapeEval(source); throw new Error('accepted invalid callable'); }
        catch (error) { shapeCheck(error.name, 'SyntaxError'); }
    }
}
print('oxc tiered eval callable shapes ok');
