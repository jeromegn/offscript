// Calls the runtime makes itself (getters, setters, Proxy traps, iterators,
// conversions, callbacks) with a known number of arguments pass them in the
// scalar slots (src/call_arguments.rs, reentry_calls).
function check(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + String(actual) + ' !== ' + String(expected));
}
var global = this;

// Receivers and strictness of accessors, called from both kinds of code.
var seen;
var accessors = {
  get sloppy() { return this; },
  get strict() { 'use strict'; return this; },
  get count() { return arguments.length; },
  get sloppyWrites() { undeclaredByGetter = 1; return 1; },
  get strictWrites() { 'use strict'; undeclaredByStrictGetter = 1; return 1; },
  set value(v) { seen = [this, v, arguments.length]; },
  set strictValue(v) { 'use strict'; seen = [this, v, arguments.length]; }
};
function readSloppy(o, k) { return o[k]; }
function readStrict(o, k) { 'use strict'; return o[k]; }
for (var round = 0; round < 3; round++) {
  for (var read of [readSloppy, readStrict]) {
    check(read(accessors, 'sloppy'), accessors, 'sloppy getter receiver');
    check(read(accessors, 'strict'), accessors, 'strict getter receiver');
    check(read(accessors, 'count'), 0, 'getter arguments');
    check(read(accessors, 'sloppyWrites'), 1, 'sloppy getter from ' + read.name);
    var error = null;
    try { read(accessors, 'strictWrites'); } catch (e) { error = e; }
    check(error instanceof ReferenceError, true, 'strict getter from ' + read.name);
    afterStrictGetter = round;
  }
}
Object.defineProperty(Number.prototype, 'boxed', { get: function () { return typeof this; }, configurable: true });
Object.defineProperty(Number.prototype, 'raw', { get: function () { 'use strict'; return typeof this; }, configurable: true });
check((5).boxed, 'object', 'sloppy getter boxes a primitive');
check((5).raw, 'number', 'strict getter keeps a primitive');
var arrowHolder = { make: function () { return { arrow: () => this }; } };
var lexical = {};
Object.defineProperty(lexical, 'x', { get: arrowHolder.make().arrow });
check(lexical.x, arrowHolder, 'arrow getter keeps its receiver');
accessors.value = 7;
check(seen[0] === accessors && seen[1] === 7 && seen[2] === 1, true, 'setter');
accessors.strictValue = undefined;
check(seen[0] === accessors && seen[1] === undefined && seen[2] === 1, true, 'strict setter');

// Exact argument counts, and lists that escape are independent.
var lists = [];
var handler = {
  get: function () { lists.push(arguments); return arguments.length; },
  has: function () { return arguments.length === 2; },
  set: function (t, k, v, r) { lists.push(arguments); return true; },
  apply: function (t, self, list) { return arguments.length * 10 + list.length; }
};
var proxy = new Proxy(function () {}, handler);
check(proxy.a, 3, 'get trap arguments');
check(proxy.b, 3, 'get trap arguments');
check(lists[0] !== lists[1] && lists[0][1] === 'a' && lists[1][1] === 'b', true, 'escaped trap arguments');
check('k' in proxy, true, 'has trap arguments');
proxy.c = 9;
check(lists[2].length === 4 && lists[2][2] === 9 && lists[2][3] === proxy, true, 'set trap arguments');
check(proxy(1, 2), 32, 'apply trap arguments');
check([3, 1, 2].sort(function () { check(arguments.length, 2, 'comparator'); return arguments[0] - arguments[1]; }).join(), '1,2,3', 'sort');
check(`${{ toString() { return 'n' + arguments.length; } }}`, 'n0', 'toString');
check(`${{ [Symbol.toPrimitive](hint) { return hint + arguments.length; } }}`, 'string1', 'toPrimitive');
var bound = {};
Object.defineProperty(bound, 'x', { get: function (p) { return [this.tag, p, arguments.length].join(); }.bind({ tag: 't' }, 4) });
check(bound.x, 't,4,1', 'bound getter');

// Iterators, with a throwing step.
var steps = 0;
var iterable = {
  [Symbol.iterator]() {
    return {
      next() { check(arguments.length <= 1, true, 'next'); if (++steps === 3) throw 'stop'; return { value: steps, done: false }; },
      return() { return {}; }
    };
  }
};
var total = 0;
try { for (var item of iterable) total += item; } catch (e) { check(e, 'stop', 'iterator throw'); }
check(total, 3, 'iterator steps');

// A callee that is not callable.
var failed = null;
try { [...{ [Symbol.iterator]: function () { return { next: 1 }; } }]; } catch (e) { failed = e; }
check(failed instanceof TypeError, true, 'next is not callable');

// Accessors and traps that only re-enter themselves are leaves without a call
// of their own; the runtime counts their depth. The budget is then restored.
function depth(run, label) {
  for (var i = 0; i < 2; i++) {
    var caught = null;
    try { run(); } catch (e) { caught = e; }
    check(caught instanceof RangeError, true, label);
  }
}
var loop = { get x() { return this.x; }, set y(v) { this.y = v; }, get z() { 'use strict'; return this.z; } };
depth(function () { return loop.x; }, 'getter depth');
depth(function () { loop.y = 1; }, 'setter depth');
depth(function () { return loop.z; }, 'strict getter depth');
var ping = {}, pong = { get x() { return ping.x; } };
Object.defineProperty(ping, 'x', { get: function () { return pong.x; } });
depth(function () { return ping.x; }, 'mutual getter depth');
var trap = new Proxy({}, { get: function (t, k, r) { return r[k]; } });
depth(function () { return trap.x; }, 'trap depth');
var counted = { get x() { return arguments.length ? 0 : this.x; } };
depth(function () { return counted.x; }, 'getter with arguments depth');

print('ok');
