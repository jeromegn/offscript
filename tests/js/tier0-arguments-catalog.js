function check(actual, expected) {
    if (actual !== expected) throw new Error(actual + ' !== ' + expected);
}
function plain(a) { var b = a + 2; return b; }
function nested(a) { function inner(b) { return arguments[0] + b; } return inner(a); }
function mapped(a) { arguments[0] = 8; return a; }
function strict(a) { 'use strict'; arguments[0] = 8; return a; }
function capture(a) { return () => arguments[0]; }
function shadow(arguments) { return arguments + 1; }
function arrowShadow(a) { return (arguments => arguments + a)(3); }
function blockShadow(a) { let result; { let arguments = a + 1; result = () => arguments; } return result(); }
function alias(a) { var arguments; return arguments[0]; }
function assigned(a) { arguments = 12; return arguments; }
function parameter(a = arguments[1]) { return a; }
function parameterCapture(a = () => arguments[1]) { return a(); }
check(plain(3), 5);
check(nested(4), 8);
check(mapped(3), 8);
check(strict(3), 3);
check(capture(9)(), 9);
check(shadow(4), 5);
check(arrowShadow(4), 7);
check(blockShadow(6), 7);
check(alias(10), 10);
check(assigned(0), 12);
check(parameter(undefined, 13), 13);
check(parameterCapture(undefined, 14), 14);
// The dynamic copy exercises first-call bytecode emission in embedded realms.
if (typeof globalThis.eval === 'function') {
    const deferred = new Function('a', 'return (() => arguments[0])() + a;');
    check(deferred(4), 8);
}
// Larger bodies keep child captures and layouts across first-call emission.
function packetOuter(seed) {
    var label = 'scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-';
    var value = seed;
    function child(delta) { value += delta; return value + arguments[0]; }
    function share() { return () => value; }
    function shadow(arguments) { return () => arguments; }
    var read = share();
    var first = child(3);
    return first + read() + shadow(7)() + label.length;
}
function packetArguments(a) {
    var label = 'scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-scope-packet-';
    return (() => arguments[0] + label.length)();
}
check(packetOuter(4), 2364);
check(packetOuter(8), 2372);
check(packetArguments(6), 2346);
print('arguments catalog ok');
