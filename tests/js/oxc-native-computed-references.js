function check(ok) { if (!ok) throw new Error('oxc computed reference'); }
function references() {
  var log = [], current = 2;
  var object = { get x() { log.push('get'); return current; }, set x(v) { log.push('set:' + v); current = v; } };
  var key = { toString() { log.push('key'); return 'x'; } };
  var assigned = object[key] = (log.push('rhs'), 9);
  check(assigned === 9 && log.join(',') === 'rhs,key,set:9');
  log.length = 0;
  var compound = object[key] += (log.push('rhs'), 3);
  check(compound === 12 && log.join(',') === 'key,get,rhs,set:12');
  log.length = 0;
  var previous = object[key]++;
  check(previous === 12 && current === 13 && log.join(',') === 'key,get,set:13');
  log.length = 0;
  try { null[key] += (log.push('rhs'), 1); } catch (e) { check(e instanceof TypeError); }
  check(log.length === 0);
  var symbol = Symbol('x');
  var symbolKey = { [Symbol.toPrimitive]() { return symbol; } };
  var target = {};
  target[symbolKey] = 7;
  target[symbolKey] *= 2;
  check(target[symbol] === 14);
  var values = new Uint8Array(2), index = 1;
  values[index] = 255;
  check(values[index]++ === 255 && values[index] === 0);
}
function* suspended(object, key) {
  object[yield key] += yield 3;
  return object;
}
for (var i = 0; i < 4; i++) {
  references();
  var log = [];
  var key = { toString() { log.push('key'); return 'x'; } };
  var object = { x: 4 };
  var g = suspended(object, key);
  check(g.next().value === key && log.length === 0);
  check(g.next(key).value === 3 && log.join(',') === 'key');
  check(g.next(5).value.x === 9 && log.join(',') === 'key');
}
print('oxc computed references ok');
