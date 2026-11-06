function eq(a, b) { if (a !== b) throw new Error(a + ' !== ' + b); }
var parent = { base: 10 };
function make(seed) {
  var object = {
    __proto__: parent,
    seed,
    read(n) { return this.seed + n + super.base; },
    get value() { return this.seed; },
    set value(n) { this.seed = n; },
    *values() { yield this.seed; },
    async later() { return this.seed; },
    async *laterValues() { yield this.seed; },
    'named-class': class { read() { return seed; } },
    '\ud800'() { return seed; },
    123() { return seed + 1; }
  };
  return object;
}
function check(n) { eq(n, 7); }
function checkResult(r) { eq(r.value, 7); }
var old;
for (var i = 0; i < 4; i++) {
  var object = make(i);
  eq(object === old, false); eq(object.read(2), i + 12); eq(object.value, i);
  object.value = 7; eq(object.values().next().value, 7); object.later().then(check); object.laterValues().next().then(checkResult);
  eq(object.read.name, 'read'); eq(Object.hasOwn(object.read, 'prototype'), false);
  eq(Object.getOwnPropertyDescriptor(object, 'value').get.name, 'get value');
  eq(Object.getOwnPropertyDescriptor(object, 'value').set.name, 'set value');
  eq(object['named-class'].name, 'named-class'); eq(new object['named-class']().read(), i);
  eq(object['\ud800'](), i); eq(object[123](), i + 1);
  eq(Object.getPrototypeOf(object), parent);
  eq(object.read.toString().indexOf('read(n)'), 0);
  old = object;
}
print('oxc object islands ok');
