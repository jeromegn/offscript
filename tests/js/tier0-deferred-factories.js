function factory(p) {
  let value = p + 1;
  const read = () => value;
  return [read, x => value = x, () => read()];
}
var first = factory(4), second = factory(9);
print(first[0]() + " " + second[0]() + " " + (first[0] === second[0]));
first[1](17);
print(first[2]() + " " + second[2]());
function early() {
  const read = () => later;
  try { read(); } catch (e) { print(e instanceof ReferenceError); }
  let later = 23;
  return read;
}
print(early()());
var arrowFactory = p => q => p + q;
print(arrowFactory(20)(3) + " " + arrowFactory(40)(2));
var obj = {value: 30, make: function(p) {
  return q => () => this.value + arguments[0] + p + q;
}};
for (var repeat = 0; repeat < 4; repeat++) print(obj.make(4)(5)());
function immutable(p) {
  const value = p;
  return () => { try { value = 1; } catch (e) { return e instanceof TypeError; } };
}
print(immutable(9)());
function scoped(p) {
  let read;
  { let value = p; read = () => value; }
  return read;
}
print(scoped(31)());
function defaults(p = 4) { return () => p; }
print(defaults()() + " " + defaults(6)());
class Plain {
  constructor(value) { this.value = value; }
}
class Replacement {
  constructor(value) { return {value: value + 1}; }
}
class Primitive {
  constructor(value) { this.value = value; return 4; }
}
print(new Plain(32).value + " " + new Replacement(33).value + " " + new Primitive(35).value);
try { Plain(1); } catch (e) { print(e instanceof TypeError); }
class WithField {
  value = 40;
  constructor(value) { this.value += value; }
}
print(new WithField(2).value);
