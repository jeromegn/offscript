function check(actual, expected) {
    if (actual !== expected) throw new Error(String(actual) + ' !== ' + String(expected));
}
function neverRun(π, second = 1) {
    // The source and UTF-16 range exist before bytecode does. 🙂
    return π + second;
}
check(neverRun.length, 1);
check(neverRun.name, 'neverRun');
function emptyKeyObject() { return { '': 7 }; }
check(emptyKeyObject()[''], 7);
check(neverRun.toString().indexOf('// The source and UTF-16 range') >= 0, true);
check(neverRun.toString().indexOf('🙂') >= 0, true);
function factory(n) {
    function sibling(x) { return n + x; }
    // This closure exists before the leaf that reads it is emitted.
    function parent(x) { return sibling(x) + n; }
    return parent;
}
var first = factory(10), second = factory(20);
for (var i = 0; i < 4; ++i) {
    check(first(i), 20 + i);
    check(second(i), 40 + i);
}
function scoped(x = 2) {
    let total = x;
    for (let i = 0; i < 3; ++i) total += i;
    try { if (x < 0) throw x; } catch (error) { total = error; }
    return total;
}
for (var j = 0; j < 4; ++j) { check(scoped(), 5); check(scoped(-1), -1); }
class Example {
    #constant() { return 3; }
    privateValue() { return this.#constant(); }
    method(x) { return this.value + x; }
    get doubled() { return this.value * 2; }
    static plus(x) { return x + 1; }
}
var example = new Example(); example.value = 7;
for (var k = 0; k < 4; ++k) {
    check(example.privateValue(), 3);
    check(example.method(k), 7 + k); check(example.doubled, 14); check(Example.plus(k), k + 1);
}
function* sequence(n) { yield n; return n + 1; }
async function later(n) { return (await n) + 1; }
async function* asyncSequence(n) { yield await n; }
for (var g = 0; g < 4; ++g) {
    var iterator = sequence(g);
    check(iterator.next().value, g); check(iterator.next().value, g + 1);
    later(5).then(function (n) { check(n, 6); });
    asyncSequence(9).next().then(function (r) { check(r.value, 9); });
}
var dynamic = false;
try { dynamic = (0, eval)('1') === 1; } catch (_) {}
if (dynamic) {
    var evaluated = (0, eval)('(function fromEval(x) { return x + 4; })');
    var constructed = new Function('x', 'return x * 3;');
    for (var e = 0; e < 4; ++e) { check(evaluated(e), e + 4); check(constructed(e), e * 3); }
    check(evaluated.toString(), 'function fromEval(x) { return x + 4; }');
}
print('tier0 deferred emission ok');
