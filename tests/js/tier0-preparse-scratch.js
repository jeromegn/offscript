function check(actual, expected) {
    if (actual !== expected) throw new Error(String(actual) + ' !== ' + String(expected));
}
function factory(seed) {
    let captured = seed;
    function update(delta) {
        'use strict';
        var twice = delta * 2;
        for (var i = 0; i < 2; i++) captured += twice;
        try { if (delta < 0) throw delta; } finally { captured++; }
        return captured + this.offset;
    }
    function view() { const key = 'offset'; return captured + this[key]; }
    function shadow(value) { { let captured = value; value += captured; } return value + captured; }
    return [update, view, shadow];
}
var a = factory(10), b = factory(20);
var receiver = {offset: 3, run: a[0], view: a[1]};
check(receiver.run(2), 22);
check(receiver.run(1), 27);
check(receiver.view(), 27);
check(a[2](4), 32);
check(b[1].call({offset: 1}), 21);
check(a[0].toString().indexOf('captured += twice') >= 0, true);
function mapped(x) { arguments[0] = x + 4; return x; }
check(mapped(3), 7);
var packetOuter = 1;
function packetAlias(a) {
    var a;
    let increment = 2;
    const extra = 3;
    packetOuter += increment;
    packetOuter = packetOuter + extra;
    return a + packetOuter;
}
check(packetAlias(4), 10);
check(packetAlias(1), 12);
function target() { return new.target; }
check(target(), undefined);
check(new target(), target);
var escaped = function (x) { var \u0061 = x + 1; return \u0061 + 'λ'.length; };
check(escaped(4), 6);
var object = {get key() { return 'ok'; }};
function properties() { return ('key' in object) && object.key; }
check(properties(), 'ok');
var arrow = (x) => { const local = x + 1; return local; };
check(arrow(3), 4);
class Box {
    #value = 7;
    value() { return (() => this.#value)(); }
}
check(new Box().value(), 7);
var maybeEval = globalThis.eval;
if (typeof maybeEval === 'function') {
    check(maybeEval('function unused() { var local = 1; return local; } 8'), 8);
    var rejected = 0;
    try { maybeEval('function unused(a) { let a; }'); } catch (e) { if (e instanceof SyntaxError) rejected++; }
    try { maybeEval('function unused() { "\\7"; "use strict"; }'); } catch (e) { if (e instanceof SyntaxError) rejected++; }
    try { maybeEval('class C { m() { return function unused() { return this.#missing; }; } }'); } catch (e) { if (e instanceof SyntaxError) rejected++; }
    try { maybeEval('function unused() { return /(/; }'); } catch (e) { if (e instanceof SyntaxError) rejected++; }
    check(rejected, 4);
}
print('preparse scratch ok');
