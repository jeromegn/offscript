// Whole-module artifacts do not provide dynamic compilation.
if (typeof globalThis.eval === 'function' && typeof globalThis.Function === 'function') {
    function same(actual, expected) {
        if (actual !== expected) throw new Error(String(actual) + ' !== ' + String(expected));
    }
    var indirect = globalThis.eval;
    var make = indirect(`let seed = 3; (class {
        #value = ++seed;
        value = this.#value;
        read() { return this.#value; }
        static value = seed;
    })`);
    var first = new make();
    var second = new make();
    same(first.value, 4);
    same(first.read(), 4);
    same(second.read(), 5);
    same(make.value, 3);
    var brandSource = `(class {
        #read() { return 41; }
        read(other) { return other.#read(); }
        static set #write(value) { this.value = value; }
        static write(other) { other.#write = 43; }
    })`;
    var BrandA = indirect(brandSource);
    var BrandB = indirect(brandSource);
    var brandA = new BrandA();
    var brandB = new BrandB();
    same(brandA.read(brandA), 41);
    same(brandB.read(brandB), 41);
    var wrongBrand = false;
    try { brandA.read(brandB); } catch (error) { wrongBrand = error instanceof TypeError; }
    same(wrongBrand, true);
    BrandA.write(BrandA);
    same(BrandA.value, 43);
    wrongBrand = false;
    try { BrandA.write(BrandB); } catch (error) { wrongBrand = error instanceof TypeError; }
    same(wrongBrand, true);
    same(BrandB.value, undefined);
    var nested = indirect('let value = 7; (function read() { return eval("++value"); })');
    same(nested(), 8);
    same(nested(), 9);
    var regexp = indirect('(function match(value) { return /a+/g.test(value); })');
    same(regexp('aaa'), true);
    same(regexp('b'), false);
    var template = indirect('(function text(value) { return `a${value}b`; })');
    same(template(4), 'a4b');
    var generator = indirect('(function* sequence() { yield 6; yield 7; })')();
    same(generator.next().value, 6);
    same(generator.next().value, 7);
    same(generator.next().done, true);
    var mixed = indirect(`let seed = 37; [
        function* sequence() { yield seed; },
        function next() { return ++seed; },
        function match(text) { return /x/.test(text); },
        function count(value = 1) { return arguments.length + value + seed; },
        function nested() { return function () { return ++seed; }; }
    ]`);
    var grow = mixed[4]();
    same(mixed[1](), 38);
    same(mixed[0]().next().value, 38);
    same(grow(), 39);
    same(mixed[1](), 40);
    same(mixed[3](2), 43);
    same(mixed[1](), 41);
    same(mixed[2]('x'), true);
    same(mixed[1].toString(), 'function next() { return ++seed; }');
    var mixedClass = indirect(`let seed = 3; [
        class { #value = seed; read() { return this.#value; } },
        function next() { return ++seed; }
    ]`);
    var Before = new mixedClass[0]();
    same(mixedClass[1](), 4);
    var After = new mixedClass[0]();
    same(Before.read(), 3);
    same(After.read(), 4);
    same(mixed[1](), 42);
    var mixedMethods = indirect(`let seed = 5; [function* () { yield seed; }, {
        read() { return this.delta + ++seed; },
        get value() { return seed; }
    }]`);
    mixedMethods[1].delta = 10;
    same(mixedMethods[1].read(), 16);
    same(mixedMethods[1].read(), 17);
    same(mixedMethods[1].value, 7);
    var mixedArrows = new Function(`
        return eval('[function* () { yield 1; }, () => [this, arguments, new.target]]');
    `);
    var receiver = {};
    var lexical = mixedArrows.call(receiver, 43)[1]();
    same(lexical[0], receiver);
    same(lexical[1][0], 43);
    same(lexical[2], undefined);
    lexical = new mixedArrows(47)[1]();
    same(lexical[0] instanceof mixedArrows, true);
    same(lexical[1][0], 47);
    same(lexical[2], mixedArrows);
    var contextual = new Function('seed', `
        return eval('(class { value = ++seed; read() { return eval("seed"); } })');
    `)(10);
    var item = new contextual();
    same(item.value, 11);
    same(item.read(), 11);
    var withClosure = new Function('with ({value: 19}) { return eval("() => ++value"); }')();
    same(withClosure(), 20);
    same(withClosure(), 21);
    var target = new Function(`return eval('(function Factory() { return () => [new.target, class { value = 1; }]; })');`)();
    var targetPair = new target()();
    same(targetPair[0], target);
    same(new targetPair[1]().value, 1);
    var parameterFactory = new Function('seed', `
        return function (C = eval('(class { value = seed; })')) { return C; };
    `)(23);
    var parameterClass = parameterFactory();
    same(new parameterClass().value, 23);
    var initializerOwner = new Function('seed', `
        return class { C = eval('(class { value = seed; })'); };
    `)(29);
    var initializerClass = new initializerOwner().C;
    same(new initializerClass().value, 29);
    var fieldReaders = new Function(`
        class Base { get value() { return this.seed; } }
        return class extends Base {
            seed = 31;
            read = eval('() => super.value');
            #read = eval('() => super["value"]');
            readPrivate() { return this.#read(); }
        };
    `)();
    var reader = new fieldReaders();
    same(reader.read(), 31);
    same(reader.read.call({seed: -1}), 31);
    same(reader.readPrivate(), 31);
    var catchDeclaration = new Function(`
        try { throw null; } catch (err) {
            eval('function err() {}');
            eval('function* err() {}');
            eval('async function err() {}');
            eval('async function* err() {}');
        }
        return typeof err;
    `);
    same(catchDeclaration(), 'function');
    same(template.toString(), 'function text(value) { return `a${value}b`; }');
}
print('oxc eval native compatibility ok');
