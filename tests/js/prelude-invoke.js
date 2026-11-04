// The preludes call user functions through __es.invoke(f, receiver, ...args)
// (Function_invoke, scalar entry fs_scalar_invoke): receivers, argument
// counts and errors as Function.prototype.call gives them.
function check(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + String(actual) + ' !== ' + String(expected));
}
function throwsType(f, label) {
  try { f(); } catch (e) { check(e instanceof TypeError, true, label + ' (' + e + ')'); return; }
  throw new Error(label + ': no TypeError');
}
// Reviver: five invoke arguments (the generic entry), receiver is the holder.
var holders = [];
var parsed = JSON.parse('{"a":1,"b":[2,3]}', function (key, value, context) {
  'use strict';
  holders.push(typeof this + ':' + key + ':' + arguments.length + ':' + (context && context.source));
  return value;
});
check(holders.join('|'), 'object:a:3:1|object:0:3:2|object:1:3:3|object:b:3:undefined|object::3:undefined', 'reviver calls');
check(parsed.b[1], 3, 'revived value');
// Replacer: four invoke arguments (the scalar entry).
var calls = [];
JSON.stringify({ x: 1 }, function (key, value) { 'use strict'; calls.push(arguments.length + ':' + (this === undefined)); return value; });
check(calls.join(), '2:false,2:false', 'replacer calls');
// toJSON: three invoke arguments; a sloppy toJSON's receiver is the value.
var date = { toJSON: function (key) { return typeof this + key; } };
check(JSON.stringify({ k: date }), '{"k":"objectk"}', 'toJSON receiver and key');
// ToPrimitive through valueOf/toString and Symbol.toPrimitive.
check(+{ valueOf: function () { return 7; } }, 7, 'valueOf');
check(`${{ toString: function () { return 'str'; } }}`, 'str', 'toString');
check(+{ [Symbol.toPrimitive]: function (hint) { return hint === 'number' ? 3 : 0; } }, 3, 'toPrimitive hint');
throwsType(function () { +{ [Symbol.toPrimitive]: 5 }; }, 'non-callable toPrimitive');
throwsType(function () { +{ valueOf: function () { return {}; }, toString: function () { return {}; } }; }, 'no primitive');
// A throwing callee propagates, and the depth budget is restored.
function deep(n) { return n === 0 ? JSON.stringify({ v: { toJSON: function () { throw new RangeError('stop'); } } }) : deep(n - 1); }
try { deep(50); throw new Error('no RangeError'); } catch (e) { check(e instanceof RangeError, true, 'thrown from toJSON'); }
for (var i = 0; i < 2000; i++) JSON.stringify({ v: date });
print('ok');
