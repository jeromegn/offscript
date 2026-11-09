// Keep direct-eval syntax in text for the whole-module runner, which has no
// dynamic compiler. Linked eager-script tests also exercise native callers.
var evalPolicyIndirect = globalThis.eval;
var evalPolicyAvailable = typeof evalPolicyIndirect === 'function';
if (evalPolicyAvailable) {
    evalPolicyIndirect(String.raw`
    function policyCheck(actual, expected, label) {
        if (actual !== expected) throw Error(label + ': ' + actual);
    }
    function policyCaller(arg) {
        var local = 3;
        var escaped = eval('(function (x) { return local + arg + x; })');
        eval('arguments[0] = 7');
        for (var i = 0; i < 300; i++) policyCheck(escaped(2), 12, 'direct scope');
        eval('var declared = 9');
        policyCheck(declared, 9, 'sloppy declaration');
        return escaped;
    }
    var policyClosure = policyCaller(4);
    policyCheck(policyClosure(1), 11, 'escaped scope');
    function policyStrict(arg) {
        'use strict';
        eval('arguments[0] = 10; var hidden = 1');
        policyCheck(arg, 5, 'strict arguments');
        policyCheck(typeof hidden, 'undefined', 'strict declaration');
    }
    policyStrict(5);
    var policyGlobal = 11;
    var policyBody = 'return this.offset + arguments[0] + policyGlobal';
    var policyFunction = Function('x', policyBody);
    var policySource = policyFunction.toString();
    for (var j = 0; j < 300; j++) policyCheck(policyFunction.call({offset: 2}, 3), 16, 'Function');
    policyCheck(policyFunction.toString(), policySource, 'source after promotion');
    policyCheck(policySource, 'function anonymous(x\n) {\n' + policyBody + '\n}', 'source');
    var policyGenerator = (function*() {}).constructor('x', 'yield x; return x + 1');
    for (var k = 0; k < 300; k++) {
        var policyIterator = policyGenerator(8);
        policyCheck(policyIterator.next().value, 8, 'generator yield');
        policyCheck(policyIterator.next().value, 9, 'generator return');
    }
    var policyAsyncDone = false, policyAsyncGeneratorDone = false;
    var PolicyAsyncFunction = (async function() {}).constructor;
    var policyAsync = PolicyAsyncFunction('x', 'return await Promise.resolve(x + 2)');
    policyAsync(5).then(function(value) { policyCheck(value, 7, 'async Function'); policyAsyncDone = true; });
    var PolicyAsyncGenerator = (async function*() {}).constructor;
    var policyAsyncGenerator = PolicyAsyncGenerator('x', 'yield await Promise.resolve(x); return x + 1');
    var policyAsyncIterator = policyAsyncGenerator(12);
    policyAsyncIterator.next().then(function(step) {
        policyCheck(step.value, 12, 'async generator yield');
        return policyAsyncIterator.next();
    }).then(function(step) { policyCheck(step.value, 13, 'async generator return'); policyAsyncGeneratorDone = true; });
`);
}
print('eval tier0 policy ok');
