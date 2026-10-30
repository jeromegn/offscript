function check(value, label) { if (!value) throw new Error(label); }
// Built-in functions own no arguments or caller properties, whether created by
// the runtime or by the JavaScript prelude. Constructors and their methods are
// checked through getOwnPropertyNames.
var expectedNames = {
  Array: 'Array', Date: 'Date', FinalizationRegistry: 'FinalizationRegistry',
  Map: 'Map', Number: 'Number', Promise: 'Promise', Set: 'Set', String: 'String',
  WeakMap: 'WeakMap', WeakRef: 'WeakRef', WeakSet: 'WeakSet',
};
function checkFunction(fn, label) {
  var names = Object.getOwnPropertyNames(fn);
  check(names.indexOf('arguments') < 0, label + ' has no own arguments');
  check(names.indexOf('caller') < 0, label + ' has no own caller');
}
for (var key in expectedNames) {
  var C = globalThis[key];
  check(typeof C === 'function', key + ' is a function');
  check(C.name === expectedNames[key], key + ' name');
  checkFunction(C, key);
  // Data descriptors only: reading an accessor such as Map.prototype.size
  // would call its getter with the wrong receiver.
  var own = Object.getOwnPropertyNames(C);
  for (var i = 0; i < own.length; i++) {
    var d = Object.getOwnPropertyDescriptor(C, own[i]);
    if (d && typeof d.value === 'function' && own[i] !== 'prototype') checkFunction(d.value, key + '.' + own[i]);
  }
  var proto = C.prototype;
  var protoNames = Object.getOwnPropertyNames(proto);
  for (var j = 0; j < protoNames.length; j++) {
    var pd = Object.getOwnPropertyDescriptor(proto, protoNames[j]);
    if (pd && typeof pd.value === 'function') checkFunction(pd.value, key + '.prototype.' + protoNames[j]);
  }
}
check(Object.getOwnPropertyNames(Object).indexOf('arguments') < 0, 'Object has no own arguments');
check(Object.getOwnPropertyNames(Object.prototype).indexOf('caller') < 0, 'Object.prototype has no own caller');
