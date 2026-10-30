// A class field is defined with CreateDataPropertyOrThrow: it throws a TypeError
// for a new field on a non-extensible `this`, and for a field that would replace a
// non-configurable own property.
function check(value, label) { if (!value) throw new Error(label); }
var threw = false;
class Frozen { f = Object.freeze(this); g = 'Test262'; }
try { new Frozen(); } catch (error) { threw = error instanceof TypeError; }
check(threw, 'new field on a frozen this throws TypeError');
threw = false;
class Base { constructor() { Object.defineProperty(this, 'k', { value: 1, writable: false, configurable: false }); } }
class Sub extends Base { k = 2; }
try { new Sub(); } catch (error) { threw = error instanceof TypeError; }
check(threw, 'field over a non-configurable property throws TypeError');
class Ok { a = 1; b = 2; }
check(new Ok().b === 2, 'ordinary fields still define');
