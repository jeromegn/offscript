// The catalog excludes static and its trivia from each method's source range.
function check(actual, expected) {
  if (actual !== expected) throw Error(actual + ' !== ' + expected);
}
function make(seed) {
  return class {
    static /* comment */ read() { return seed; }
    static // line comment
    get value() { return seed + 1; }
    static /* before async */ async later() { return seed + 2; }
    static /* before star */ *values() { yield seed + 3; }
    static '\ud800'() { return seed + 4; }
  };
}
for (var i = 0; i < 4; i++) {
  var C = make(i);
  check(C.read(), i);
  check(C.value, i + 1);
  check(C.values().next().value, i + 3);
  check(C['\ud800'](), i + 4);
  check(C.read.toString().indexOf('read()'), 0);
  check(Object.getOwnPropertyDescriptor(C, 'value').get.toString().indexOf('get value()'), 0);
}
C.later().then(function (value) { check(value, 5); });
print('oxc static method spans ok');
