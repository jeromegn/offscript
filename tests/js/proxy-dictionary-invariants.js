// get and set traps over dictionary-mode targets check the invariant against
// the target's live own property after the trap has run.
function check(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + String(actual) + ' !== ' + String(expected));
}
function outcome(f) { try { return f(); } catch (e) { return e.name; } }
function dictionary() {
  var o = {};
  for (var i = 0; i < 300; i++) o['p' + i] = i;
  delete o.p1;
  return o;
}
function read(p, a, b) { return p[a + b]; }
var target = dictionary(), answer = 'trap';
var proxy = new Proxy(target, { get: function () { return answer; } });
for (var i = 0; i < 20; i++) {
  check(proxy.p2, 'trap', 'configurable');
  check(read(proxy, 'p', '3'), 'trap', 'computed configurable');
  check(proxy.p1, 'trap', 'deleted');
  check(proxy.never, 'trap', 'absent');
  check(read(proxy, 'ne', 'ver2'), 'trap', 'computed absent');
}
Object.defineProperty(target, 'p2', { value: 2, writable: false, configurable: false });
check(outcome(function () { return proxy.p2; }), 'TypeError', 'fixed value');
check(outcome(function () { return read(proxy, 'p', '2'); }), 'TypeError', 'computed fixed value');
answer = 2;
check(proxy.p2, 2, 'same value');
Object.defineProperty(target, 'p4', { value: 4, writable: true, configurable: false });
check(proxy.p4, 2, 'writable but not configurable');
Object.defineProperty(target, 'p5', { set: function () {}, get: undefined, configurable: false });
check(outcome(function () { return proxy.p5; }), 'TypeError', 'getterless');
answer = undefined;
check(proxy.p5, undefined, 'getterless undefined');
var changing = dictionary();
var changer = new Proxy(changing, { get: function (t, key) {
  Object.defineProperty(t, key, { value: 'fixed', writable: false, configurable: false });
  return 'other';
} });
check(outcome(function () { return changer.p6; }), 'TypeError', 'trap fixes own');
check(outcome(function () { return changer.brandNew; }), 'TypeError', 'trap adds own');
var inherited = Object.create(Object.freeze({ up: 1 }));
for (i = 0; i < 300; i++) inherited['q' + i] = i;
delete inherited.q0;
check(new Proxy(inherited, { get: function () { return 9; } }).up, 9, 'inherited imposes nothing');
var nested = new Proxy(new Proxy(target, {}), { get: function () { return 3; } });
check(outcome(function () { return nested.p2; }), 'TypeError', 'nested proxy');
var symbol = Symbol('fixed');
Object.defineProperty(target, symbol, { value: 1, configurable: false, writable: false });
check(outcome(function () { return new Proxy(target, { get: function () { return 0; } })[symbol]; }), 'TypeError', 'symbol');
var accepting = new Proxy(target, { set: function () { return true; } });
check(Reflect.set(accepting, 'p2', 2), true, 'same value set');
check(outcome(function () { return Reflect.set(accepting, 'p2', 3); }), 'TypeError', 'fixed value set');
check(Reflect.set(accepting, 'p4', 0), true, 'writable set');
check(Reflect.set(accepting, 'never', 0), true, 'absent set');
check(Reflect.set(accepting, 'p6', 0), true, 'configurable set');
Object.defineProperty(target, 'p7', { get: function () { return 1; }, configurable: false });
check(outcome(function () { accepting.p7 = 1; }), 'TypeError', 'setterless');
var lock = new Proxy(dictionary(), { set: function (t, key) {
  Object.defineProperty(t, key, { value: 'fixed', writable: false, configurable: false });
  return true;
} });
check(outcome(function () { lock.p10 = 'other'; }), 'TypeError', 'set trap fixes own');
check(outcome(function () { lock.newKey = 'other'; }), 'TypeError', 'set trap adds own');
var compact = new Proxy({p: 2}, { set: function () { return true; } });
check(Reflect.set(compact, 'p', 0), true, 'compact configurable set');
check(Reflect.set(compact, 'absent', 0), true, 'compact absent set');
console.log('dictionary invariants ok');
