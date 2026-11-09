function check(condition, message) {
  if (!condition) throw new Error(message);
}
function make(value) {
  function ordinary(first, second) { return [value, this, first, second]; }
  function strict(first) { 'use strict'; return [value, this, first]; }
  var arrow = (first) => [value, this, first];
  var method = { run(first) { return [value, this, first]; } }.run;
  function* generator(first) { yield value + first; }
  return [ordinary, strict, arrow, method, generator];
}
var receiver = { marker: 17 };
var batches = [];
for (var i = 0; i < 64; i++) batches.push(make.call(receiver, i));
JAWSM.collectGarbage();
for (var i = 0; i < batches.length; i++) {
  var functions = batches[i];
  var ordinary = functions[0], strict = functions[1], arrow = functions[2];
  var method = functions[3], generator = functions[4];
  check(ordinary.length === 2 && ordinary.name === 'ordinary', 'ordinary metadata');
  check(strict.length === 1 && strict.name === 'strict', 'strict metadata');
  check(arrow.length === 1 && arrow.name === 'arrow', 'arrow metadata');
  check(method.length === 1 && method.name === 'run', 'method metadata');
  check(generator.length === 1 && generator.name === 'generator', 'generator metadata');
  var result = ordinary.call(receiver, 2, 3);
  check(result[0] === i && result[1] === receiver && result[2] === 2 && result[3] === 3, 'ordinary capture');
  check(strict.call(undefined, 4)[1] === undefined, 'strict receiver');
  check(arrow.call({}, 5)[1] === receiver && arrow(5)[0] === i, 'arrow receiver and capture');
  check(method.call(receiver, 6)[0] === i && method.call(receiver, 6)[1] === receiver, 'method capture');
  check(generator(7).next().value === i + 7, 'generator capture');
  var instance = new ordinary(8, 9);
  check(instance[0] === i, 'constructor return');
  check(ordinary.prototype.constructor === ordinary, 'prototype constructor');
  check(i === 0 || ordinary.prototype !== batches[i - 1][0].prototype, 'independent prototypes');
  check(!Object.prototype.hasOwnProperty.call(arrow, 'prototype'), 'arrow has no prototype');
  check(!Object.prototype.hasOwnProperty.call(method, 'prototype'), 'method has no prototype');
  check(ordinary.toString().indexOf('function ordinary(first, second)') === 0, 'source descriptor');
  check(strict.toString().indexOf("'use strict'") !== -1, 'strict source descriptor');
}
batches[0][0].custom = receiver;
check(batches[1][0].custom === undefined, 'independent property maps');
print('function site initialization ok');
