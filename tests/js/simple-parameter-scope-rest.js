function check(a, e, l) { if (a !== e) throw new Error(l + ': ' + a + ' !== ' + e); }
function r1(...xs) { return xs; }
check(r1(1, 2, 3).length, 3, 'rest length'); check(Array.isArray(r1()), true, 'rest array');
function r2(a, b, ...xs) { return a + b + xs.join(); }
check(r2(1, 2, 3, 4), '33,4', 'rest after params');
function r3(a = 5, ...xs) { return a + xs.length; }
check(r3(), 5, 'default and rest'); check(r3(undefined, 1, 2), 7, 'default undefined');
function r4(...xs) { var xs; return xs; }
check(r4(1).length, 1, 'var redeclares rest');
function r5(...xs) { return arguments.length + ':' + xs.length; }
check(r5(1, 2), '2:2', 'arguments with rest');
function r6(...xs) { xs.push(9); return arguments[0]; }
check(r6(1), 1, 'unmapped arguments');
function r7(...xs) { return () => xs.length + arguments.length; }
check(r7(1, 2)(), 4, 'arrow captures rest and arguments');
function r9(...arguments) { return arguments.length; }
check(r9(1, 2), 2, 'rest named arguments');
check(r1.length, 0, 'function length with rest'); check(r2.length, 2, 'length before rest');
var r10 = (function () { 'use strict'; return function (a, ...xs) { return this; }; })();
check(r10(), undefined, 'strict rest');
function r11(...xs) { function inner() { return xs; } return inner(); }
check(r11(1, 2).length, 2, 'closure over rest');
print('rest ok');
