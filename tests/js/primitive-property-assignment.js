function check(value, label) { if (!value) throw new Error(label); }

function strictAssign(target, key) {
  'use strict';
  target[key] = 1;
}
function sloppyAssign(target, key) {
  target[key] = 1;
}

var symbol = Symbol('66');
var primitives = ['text', 1, true, symbol, 2n];
for (var i = 0; i < primitives.length; i++) {
  var threw = null;
  try { strictAssign(primitives[i], 'a'); } catch (error) { threw = error; }
  check(threw instanceof TypeError, 'strict named assignment to a primitive is a TypeError (' + i + ')');
  threw = null;
  try { strictAssign(primitives[i], 62); } catch (error) { threw = error; }
  check(threw instanceof TypeError, 'strict indexed assignment to a primitive is a TypeError (' + i + ')');
}

for (var j = 0; j < primitives.length; j++) {
  var failed = null;
  try { sloppyAssign(primitives[j], 'a'); sloppyAssign(primitives[j], 62); } catch (error) { failed = error; }
  check(failed === null, 'sloppy assignment to a primitive is ignored (' + j + ')');
}

check(symbol.a === undefined, 'symbol has no own a after sloppy assignment');
check(symbol[62] === undefined, 'symbol has no indexed value after sloppy assignment');
check(symbol.toString() === 'Symbol(66)', 'Symbol.prototype.toString still works');
