// An anonymous function initializing a class field is named after the field;
// a private field is named with its "#" prefix.
function check(value, label) { if (!value) throw new Error(label); }
class C {
  static #field = () => 'Test262';
  static field = function () { return 42; };
  #inst = () => 1;
  pub = () => 2;
  static accessPrivateField() { return this.#field; }
  getInst() { return this.#inst; }
}
var c = new C();
check(C.accessPrivateField().name === '#field', 'static private field name: ' + C.accessPrivateField().name);
check(C.field.name === 'field', 'static public field name: ' + C.field.name);
check(c.getInst().name === '#inst', 'instance private field name: ' + c.getInst().name);
check(c.pub.name === 'pub', 'instance public field name: ' + c.pub.name);
