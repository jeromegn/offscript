function assert(ok, message) { if (!ok) throw new Error(message); }
function result(r, v, done) {
  assert(r.value === v && r.done === done, 'result values');
  assert(Object.getPrototypeOf(r) === Object.prototype, 'prototype');
  assert(Reflect.ownKeys(r).join(',') === 'value,done', 'key order');
  for (const key of ['value', 'done']) {
    const d = Object.getOwnPropertyDescriptor(r, key);
    assert(d.writable && d.enumerable && d.configurable && !('get' in d), 'data descriptor');
  }
}
function* values() { yield 11; yield 22; return 33; }
const g = values();
const a = g.next(); result(a, 11, false);
Object.freeze(a);
const b = g.next(); result(b, 22, false);
assert(a !== b, 'fresh object');
b.value = 44; delete b.done; b.extra = 5;
result(g.next(), 33, true);
const c = g.next(); result(c, undefined, true);
assert(c !== g.next(), 'fresh completed result');
assert(a.value === 11 && a.done === false, 'independent values');
Object.defineProperty(c, 'value', { get() { return 9; } });
assert(c.value === 9, 'accessor materialization');
let setterCalls = 0;
const inheritedSetter = Object.create(null);
inheritedSetter.set = function (v) { setterCalls++; };
inheritedSetter.configurable = true;
Object.defineProperty(Object.prototype, 'value', inheritedSetter);
Object.defineProperty(Object.prototype, 'done', inheritedSetter);
try {
  result(values().next(), 11, false);
  result([7][Symbol.iterator]().next(), 7, false);
  result(new Set([8]).values().next(), 8, false);
  assert(setterCalls === 0, 'CreateDataProperty bypasses inherited setters');
} finally { delete Object.prototype.value; delete Object.prototype.done; }
const iterator = { [Symbol.iterator]() { return this; }, next() { return a; } };
function* delegate() { yield* iterator; }
assert(delegate().next() === a, 'delegated result identity');
print('ok');
