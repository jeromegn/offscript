// A script that binds the name `undefined` nowhere, and has no `with` or direct
// eval, reads the global object's immutable `undefined` without a lookup
// (may_rebind_undefined in vendor/jawsm/src/lib.rs). undefined-shadowing.js
// binds the name; src/units.rs covers direct eval.
function eq(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + String(actual) + ' !== ' + String(expected));
}
eq(typeof undefined, 'undefined', 'typeof');
eq(delete undefined, false, 'delete');
eq((function (x) { return x === undefined; })(), true, 'comparison');
eq((function () { return function () { return function () { return undefined; }; }; })()()(), void 0, 'nested closures');
eq(Object.getOwnPropertyDescriptor(globalThis, 'undefined').writable, false, 'descriptor');
eq([undefined, 1].indexOf(undefined), 0, 'argument');
eq(String(undefined), 'undefined', 'conversion');
class Holder { static read() { return undefined; } field = undefined; }
eq(Holder.read(), void 0, 'class method'); eq(new Holder().field, void 0, 'class field');
print('undefined reads ok');
