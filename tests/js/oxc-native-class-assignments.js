function eq(a, b) { if (a !== b) throw new Error(a + ' !== ' + b); }
var events = '';
function target(o) { events += 'target;'; return o; }
var assigned;
function make(seed) {
  var object = {}, expression;
  assigned = class { read() { return seed; } };
  expression = (target(object).value = class extends assigned {});
  object['second'] = class {};
  eq(assigned.name, 'assigned'); eq(object.value.name, ''); eq(object.second.name, '');
  eq(expression, object.value); eq(new expression().read(), seed);
  var calls = 0, receiver = { set value(v) { calls++; eq(v.prototype.read(), seed); } };
  receiver.value = class { read() { return seed; } };
  eq(calls, 1);
  return assigned;
}
var old;
for (var i = 0; i < 4; i++) { var C = make(i); eq(old === C, false); old = C; }
eq(events, 'target;target;target;target;');
print('oxc class assignments ok');
