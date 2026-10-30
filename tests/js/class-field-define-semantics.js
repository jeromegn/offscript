// A class field is defined on the new instance (CreateDataPropertyOrThrow), so
// an inherited setter of the same name does not run.
function check(value, label) { if (!value) throw new Error(label); }
var setterRuns = 0;
class Super { set f(v) { setterRuns++; } }
class Base extends Super { f = 'Test262'; }
var o = new Base();
check(setterRuns === 0, 'inherited setter did not run');
var d = Object.getOwnPropertyDescriptor(o, 'f');
check(d !== undefined && d.value === 'Test262', 'own data property holds the value');
check(d.writable === true && d.enumerable === true && d.configurable === true, 'field attributes');
