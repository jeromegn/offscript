function check(ok) { if (!ok) throw new Error('oxc logical assignment'); }
function assign(initial) {
  var reads = 0, writes = 0, keys = 0, rights = 0, value = initial;
  var object = { get x() { reads++; return value; }, set x(v) { writes++; value = v; } };
  var key = { toString() { keys++; return 'x'; } };
  var a = object[key] &&= (++rights, 5);
  var b = object[key] ||= (++rights, 6);
  var c = object[key] ??= (++rights, 7);
  check(reads === 3 && writes === 1 && keys === 3 && rights === 1);
  check(a === (initial ? 5 : initial) && b === (initial ? 5 : 6) && c === b);
  var named;
  named ||= function () {};
  check(named.name === 'named');
  const truthy = 1, falsy = 0, present = false;
  check((truthy ||= 2) === 1 && (falsy &&= 2) === 0 && (present ??= 2) === false);
  var caught = false;
  try { truthy &&= 2; } catch (e) { caught = e instanceof TypeError; }
  check(caught);
}
function* suspended(object, key) {
  var a = object[key] ??= yield 3;
  return [a, object[key]];
}
for (var i = 0; i < 4; i++) {
  assign(0); assign(1); assign(null);
  var calls = 0;
  var key = { toString() { calls++; return 'x'; } };
  var object = {};
  var g = suspended(object, key);
  check(g.next().value === 3 && calls === 1);
  var r = g.next(5);
  check(r.done && r.value.join(',') === '5,5' && calls === 2);
  var h = suspended(object, key);
  check(h.next().done && calls === 4);
}
print('oxc logical assignment ok');
