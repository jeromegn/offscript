// Computed reads through Proxies: own, inherited, changing and accessor traps,
// the target's invariants for names known and unknown to the module.
function check(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + String(actual) + ' !== ' + String(expected));
}
function name(f) { try { return f(); } catch (e) { return e.name; } }
function fresh(text) { return text.split('').join(''); }
function read(o, k) { return o[k]; }
var i;

// A literal handler, short and long keys, equal text in different Strings.
var long = 'segment/'.repeat(20) + 'page', store = { alpha: 1, get: 'data' };
store[long] = 2;
var literal = new Proxy(store, { a: 0, b: 0, c: 0, d: 0, get: function (t, k) { return t[k]; }, has: function () { return true; } });
for (i = 0; i < 50; i++) {
  check(read(literal, 'alpha'), 1, 'literal key');
  check(read(literal, fresh('alpha')), 1, 'fresh key');
  check(read(literal, long), 2, 'long key');
  check(read(literal, fresh(long)), 2, 'fresh long key');
  check(read(literal, fresh('unknown') + i), undefined, 'unknown key');
  check(read(literal, 'get'), 'data', 'target field named as a trap');
}

// Traps inherited through classes, then shadowed, removed and re-parented.
class Base { get(t, k, r) { return 'base ' + k + (r === inherited); } }
class Middle extends Base { set() { return true; } }
class Leaf extends Middle { constructor() { super(); this.tag = 1; } }
var handler = new Leaf(), inherited = new Proxy({}, handler);
for (i = 0; i < 20; i++) check(read(inherited, 'x'), 'base xtrue', 'inherited trap');
Middle.prototype.get = function (t, k) { return 'middle ' + k; };
check(read(inherited, 'x'), 'middle x', 'trap added between');
handler.get = function (t, k) { return 'own ' + k; };
check(read(inherited, 'x'), 'own x', 'own trap');
delete handler.get;
check(read(inherited, 'x'), 'middle x', 'own trap deleted');
delete Middle.prototype.get;
check(read(inherited, 'x'), 'base xtrue', 'middle trap deleted');
Object.setPrototypeOf(handler, { get: function () { return 'moved'; } });
check(read(inherited, 'x'), 'moved', 'handler prototype replaced');
Object.setPrototypeOf(handler, null);
check(read(inherited, 'x'), undefined, 'handler with a null prototype');

// No trap: Object.prototype.get appears and goes.
var bare = new Proxy({ x: 5 }, {});
for (i = 0; i < 20; i++) check(read(bare, 'x'), 5, 'no trap');
Object.prototype.get = function () { return 'global'; };
check(read(bare, 'x'), 'global', 'trap on Object.prototype');
delete Object.prototype.get;
check(read(bare, 'x'), 5, 'trap removed from Object.prototype');

// Accessor traps run once per read with the handler as receiver; a trap can
// be undefined, null or not callable.
var gets = 0, self, trapped = Object.create({ get get() { gets++; self = this; return function () { return 'made'; }; } });
var accessor = new Proxy({}, trapped);
for (i = 0; i < 5; i++) check(read(accessor, 'q'), 'made', 'accessor trap');
check(gets, 5, 'accessor count'); check(self, trapped, 'accessor receiver');
[undefined, null].forEach(function (none) { check(read(new Proxy({ x: 6 }, { get: none }), 'x'), 6, 'empty trap'); });
check(name(function () { return read(new Proxy({}, { get: 1 }), 'x'); }), 'TypeError', 'uncallable trap');

// A handler that is itself a Proxy, an Array, a Map or a dictionary.
var asked = [];
var meta = new Proxy({}, new Proxy({ get: function () { return 'meta'; } }, { get: function (t, k) { asked.push(k); return t[k]; } }));
check(read(meta, 'x'), 'meta', 'Proxy handler'); check(asked.join(), 'get', 'handler reads');
[[], new Map()].forEach(function (h) {
  // Map.prototype.get is a callable trap: it looks up the target in the Map.
  check(read(new Proxy({ x: 7 }, h), 'x'), h instanceof Map ? undefined : 7, 'exotic handler');
});
var many = {};
for (i = 0; i < 200; i++) many['m' + i] = i;
delete many.m3; many.get = function (t, k) { return 'dictionary ' + k; };
check(read(new Proxy({}, many), 'x'), 'dictionary x', 'dictionary handler');

// Invariants, with the property fixed before or during the trap, and with a
// name that only run-time text spells.
var secret = fresh('zq') + 4711, answer = 'wrong';
[['known', 'fixed'], ['run-time', secret]].forEach(function (pair) {
  var label = pair[0], k = pair[1], target = {};
  Object.defineProperty(target, k, { value: 1, configurable: false, writable: false });
  var p = new Proxy(target, { get: function () { return answer; } });
  answer = 'wrong';
  check(name(function () { return read(p, k); }), 'TypeError', label + ' fixed value');
  check(name(function () { return read(p, fresh(k)); }), 'TypeError', label + ' fixed value, fresh key');
  answer = 1;
  check(read(p, k), 1, label + ' same value');
  var hidden = {};
  Object.defineProperty(hidden, k, { set: function () {}, configurable: false });
  p = new Proxy(hidden, { get: function () { return answer; } });
  check(name(function () { return read(p, k); }), 'TypeError', label + ' getterless');
  answer = undefined;
  check(read(p, k), undefined, label + ' getterless undefined');
  p = new Proxy({}, { get: function (t, key) { Object.defineProperty(t, key, { value: 3 }); return 4; } });
  check(name(function () { return read(p, k + 'late'); }), 'TypeError', label + ' fixed by the trap');
  p = new Proxy([7], { get: function () { return 9; } });
  check(read(p, '0'), 9, label + ' array element');
  check(name(function () { return read(new Proxy(Object.freeze([7]), { get: function () { return 9; } }), '0'); }), 'TypeError', label + ' frozen element');
});

// The trap gets the key as a string, and nested, callable and revoked Proxies.
var seen = [];
var spy = new Proxy(function () {}, { get: function (t, k) { seen.push(typeof k + ':' + String(k)); return k; } });
read(spy, 'lit'); read(spy, fresh('made')); read(spy, 12); read(spy, { toString: function () { return 'obj'; } });
var symbol = Symbol('s');
check(read(spy, symbol), symbol, 'symbol key');
check(seen.join(), 'string:lit,string:made,string:12,string:obj,symbol:Symbol(s)', 'trap keys');
check(read(new Proxy(literal, {}), 'alpha'), 1, 'nested');
check(read(Object.create(literal), fresh('alpha')), 1, 'inherited Proxy');
var revoked = Proxy.revocable({}, {}); revoked.revoke();
check(name(function () { return read(revoked.proxy, 'x'); }), 'TypeError', 'revoked');

console.log('proxy keys ok');
