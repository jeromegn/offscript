function check(ok) { if (!ok) throw new Error('oxc delete reference'); }
function remove(parameter) {
  var x = 7, conversions = 0, getters = 0, effects = 0;
  check(!delete parameter && !delete x && delete absentOxcDeleteName);
  { let x = 2; check(!delete x && x === 2); }
  check(x === 7);
  var key = { toString() { conversions++; return 'x'; } };
  var object = { get x() { getters++; return 1; } };
  check(delete object[key] && conversions === 1 && getters === 0);
  check(!('x' in object));
  check(delete (effects++, 42) && effects === 1);
  var caught = false;
  try { delete null[(effects++, key)]; } catch (e) { caught = e instanceof TypeError; }
  check(caught && effects === 2 && conversions === 1);
  var symbol = Symbol('x');
  object[symbol] = 9;
  check(delete object[symbol] && !(symbol in object));
}
function strictRemove() {
  'use strict';
  var object = Object.defineProperty({}, 'x', { value: 1 });
  try { delete object.x; } catch (e) { return e instanceof TypeError; }
  return false;
}
function* suspended() { return delete (yield 1)[yield 2]; }
for (var i = 0; i < 4; i++) {
  remove(i); check(strictRemove());
  var object = { x: 3 }, g = suspended();
  check(g.next().value === 1 && g.next(object).value === 2);
  var r = g.next('x');
  check(r.done && r.value === true && !('x' in object));
}
print('oxc delete references ok');
