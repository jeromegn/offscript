// Eval factories borrow their checked owner when outlining native closures.
function factoryCheck(actual, expected) {
    if (!Object.is(actual, expected)) throw new Error(String(actual) + ' != ' + String(expected));
}
if (typeof eval === 'function' && typeof Function === 'function') {
    var factoryEval = eval;
    var factory = factoryEval('(function factory(value) { var total = value; return function add(step) { total += step; return total; }; })');
    var earlier = [];
    for (var i = 0; i < 8; i++) {
        var add = factory(i);
        factoryCheck(add(2), i + 2);
        factoryCheck(add(3), i + 5);
        earlier.push(add);
    }
    for (var i = 0; i < earlier.length; i++) factoryCheck(earlier[i](1), i + 6);
    factoryCheck(factory.name, 'factory');
    factoryCheck(factory.length, 1);
    factoryCheck(factory(0).name, 'add');
    factoryCheck(factory(0).length, 1);
    factoryCheck(factory(0).toString(), 'function add(step) { total += step; return total; }');
    factoryCheck(factory(0) === factory(0), false);
    var declared = factoryEval('(function(value) { function read() { return value; } return read; })');
    for (var i = 0; i < 8; i++) {
        factoryCheck(declared(i)(), i);
        factoryCheck(declared(i).name, 'read');
    }
    var arrows = factoryEval('(value) => (next) => () => value + next');
    for (var i = 0; i < 8; i++) {
        var arrow = arrows(i)(2);
        factoryCheck(arrow(), i + 2);
        factoryCheck(Object.hasOwn(arrow, 'prototype'), false);
    }
    var recur = factoryEval('(function() { return function factorial(n) { return n < 2 ? 1 : n * factorial(n - 1); }; })');
    for (var i = 0; i < 8; i++) factoryCheck(recur()(5), 120);
    var block = factoryEval('(function(value) { var reads = []; for (let n = 0; n < 3; n++) { let x = value + n; reads.push(() => ++x); } return reads; })');
    for (var i = 0; i < 8; i++) {
        var reads = block(i);
        factoryCheck(reads[0](), i + 1);
        factoryCheck(reads[1](), i + 2);
        factoryCheck(reads[0](), i + 2);
        factoryCheck(reads[2](), i + 3);
    }
    var lexical = factoryEval('(function(value) { arguments[0] += 2; return () => this.base + value + arguments[0]; })');
    for (var i = 0; i < 8; i++) factoryCheck(lexical.call({base: 3}, i).call(null), 3 + (i + 2) * 2);
    var defaults = factoryEval('(function(value, read = () => value) { var value = 99; return read; })');
    for (var i = 0; i < 8; i++) factoryCheck(defaults(i)(), i);
    var direct = new Function('value', 'return eval("(function(delta) { return () => value + delta; })");');
    for (var i = 0; i < 8; i++) factoryCheck(direct(i)(3)(), i + 3);
    var siblings = factoryEval('function makeLeft(v) { return () => v; } function makeRight(v) { return () => v + 1; } [makeLeft, makeRight]');
    for (var i = 0; i < 8; i++) {
        factoryCheck(siblings[0](i)(), i);
        factoryCheck(siblings[1](i)(), i + 1);
    }
    var strict = factoryEval('(function(value) { "use strict"; return function() { return this === undefined ? value : -1; }; })');
    for (var i = 0; i < 8; i++) factoryCheck(strict(i)(), i);
    var throwing = factoryEval('(function(value) { return () => { throw value; }; })');
    for (var i = 0; i < 8; i++) {
        try { throwing(i)(); throw new Error('missing exception'); }
        catch (value) { factoryCheck(value, i); }
    }
}
print('oxc tiered eval factories ok');
