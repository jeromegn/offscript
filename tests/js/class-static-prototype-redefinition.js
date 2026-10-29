// A static method or accessor named "prototype" redefines the constructor's
// non-configurable prototype property, which throws a TypeError.
function check(value, label) { if (!value) throw new Error(label); }
function throwsTypeError(source) {
  try { (0, eval)(source); } catch (error) { return error instanceof TypeError; }
  return false;
}
var threw = false;
try { class C { static ['prototype']() {} } } catch (error) { threw = error instanceof TypeError; }
check(threw, 'static computed method named prototype throws');
threw = false;
try { class D { static get ['prototype']() {} } } catch (error) { threw = error instanceof TypeError; }
check(threw, 'static computed getter named prototype throws');
class E { ['prototype']() {} }
check(typeof E.prototype.prototype === 'function', 'instance method named prototype is allowed');
