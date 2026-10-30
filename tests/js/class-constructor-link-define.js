// A subclass's prototype.constructor is an own, non-enumerable data property
// defined directly; an inherited setter for "constructor" must not run.
function check(value, label) { if (!value) throw new Error(label); }
var setterRuns = 0;
var Base = function () {};
Object.defineProperty(Base.prototype, 'constructor', {
  set: function () { setterRuns++; }, configurable: true
});
class Sub extends Base {}
check(setterRuns === 0, 'inherited constructor setter did not run');
var d = Object.getOwnPropertyDescriptor(Sub.prototype, 'constructor');
check(d !== undefined && d.value === Sub, 'own constructor is Sub');
check(d.writable === true && d.enumerable === false && d.configurable === true, 'constructor attributes');
