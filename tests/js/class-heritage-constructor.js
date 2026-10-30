// ClassDefinitionEvaluation: a non-null heritage must be a constructor whose
// prototype property is an object or null.
function check(value, label) { if (!value) throw new Error(label); }
var threw = false;
try { class A extends (() => {}) {} } catch (error) { threw = error instanceof TypeError; }
check(threw, 'arrow heritage throws TypeError');
threw = false;
try { class B extends function* () {} {} } catch (error) { threw = error instanceof TypeError; }
check(threw, 'generator heritage throws TypeError');
threw = false;
try { class C extends undefined {} } catch (error) { threw = error instanceof TypeError; }
check(threw, 'undefined heritage throws TypeError');
class D extends null {}
class E extends Object {}
check(Object.getPrototypeOf(E.prototype) === Object.prototype, 'Object heritage prototype');
