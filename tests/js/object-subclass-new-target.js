// Object called with a NewTarget other than Object (a subclass) creates an
// ordinary object from NewTarget.prototype; a direct new Object(value) still
// returns the value or its wrapper.
function check(value, label) { if (!value) throw new Error(label); }
class S extends Object {}
var s = new S();
check(s instanceof S, 'subclass instance');
check(Object.getPrototypeOf(s) === S.prototype, 'subclass prototype');
var v = { a: 1 };
check(new Object(v) === v, 'direct new Object keeps the object');
check(new Object(3) instanceof Number, 'direct new Object wraps a primitive');
check(typeof new Object(null) === 'object', 'direct new Object(null)');
