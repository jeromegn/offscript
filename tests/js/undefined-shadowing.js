// Bindings named `undefined` shadow the global one; a script with any such
// binding resolves every reference to the name (may_rebind_undefined in
// vendor/jawsm/src/lib.rs).
function eq(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + String(actual) + ' !== ' + String(expected));
}
var undefined = 1; // no effect: the global property is not writable
eq(undefined, void 0, 'global var');
eq((function (undefined) { return undefined; })(2), 2, 'parameter');
eq((function () { var undefined = 3; return undefined; })(), 3, 'var');
eq((function () { { let undefined = 4; return undefined; } })(), 4, 'let');
eq((function () { try { throw 5; } catch (undefined) { return undefined; } })(), 5, 'catch');
eq((function () { function undefined() { return 6; } return undefined(); })(), 6, 'function');
eq((function () { class undefined { static f() { return 7; } } return undefined.f(); })(), 7, 'class');
eq((function () { var { undefined } = { undefined: 8 }; return undefined; })(), 8, 'pattern');
eq((function () { var undefined = 9; return function () { return undefined; }; })()(), 9, 'closure');
eq([1, 2].map(function (x, undefined) { return undefined; }).join(), '0,1', 'callback parameter');
eq((function () { return undefined; })(), void 0, 'unshadowed read');
eq((function () { 'use strict'; try { undefined = 1; } catch (e) { return e instanceof TypeError; } return false; })(), true, 'strict assignment');
print('undefined shadowing ok');
