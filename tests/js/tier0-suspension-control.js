function expect(value, expected) {
  if (JSON.stringify(value) !== expected) throw new Error(JSON.stringify(value) + ' != ' + expected);
}
var events = [];
function iterable() {
  return {
    [Symbol.iterator]: function () { return this; },
    next: function () { return { value: 2, done: false }; },
    return: function () { events.push('closed'); return {}; }
  };
}
function* consume() {
  try {
    for (let n of iterable()) {
      try { yield n; } finally { events.push('inner'); yield 3; }
    }
  } finally { events.push('outer'); }
}
var c = consume();
expect(c.next(), '{"value":2,"done":false}');
consume(); // tiers up the function while c remains suspended in bytecode
function nestedResume(g, action, value, depth) {
  var a = 1, b = 2, d = 3, e = 4;
  if (depth) return nestedResume(g, action, value, depth - 1) || a + b + d + e;
  return g[action](value);
}
expect(nestedResume(c, 'return', 9, 4), '{"value":3,"done":false}');
expect(nestedResume(c, 'next', 0, 2), '{"value":9,"done":true}');
expect(events, '["inner","closed","outer"]');
events.length = 0;
var t = consume();
t.next();
expect(t.throw(7), '{"value":3,"done":false}');
try { t.next(); throw new Error('missing throw'); } catch (e) { expect(e, '7'); }
expect(events, '["inner","closed","outer"]');
function* abrupt() { try { yield 1; } finally { yield 2; return 11; } }
var a = abrupt(); a.next(); abrupt();
expect(a.return(5), '{"value":2,"done":false}');
expect(a.next(), '{"value":11,"done":true}');
var started = 0;
function* unstarted() { started++; yield 1; }
var u = unstarted(); expect(u.return(3), '{"value":3,"done":true}'); expect(started, '0');
var u2 = unstarted(); try { u2.throw(4); } catch (e) { expect(e, '4'); } expect(started, '0');
function* delegate() { return yield* {
  [Symbol.iterator]: function () { return this; },
  next: function () { return { value: 1, done: false }; },
  return: function () { events.push('delegate closed'); return {}; }
}; }
var d = delegate(); d.next(); delegate();
try { d.throw(5); throw new Error('missing delegate error'); } catch (e) {
  if (!(e instanceof TypeError)) throw e;
}
expect(events, '["inner","closed","outer","delegate closed"]');
print('suspension control');
function* names([C = class { static observed = this.name; }]) { yield [C.name, C.observed]; }
expect(names([]).next(), '{"value":["C","C"],"done":false}');
expect(names([]).next(), '{"value":["C","C"],"done":false}');
