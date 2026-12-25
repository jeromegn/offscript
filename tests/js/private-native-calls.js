// The runtime's private natives behind Promise, JSON, URI and collection
// operations take the plain call path when their bodies cannot observe the
// call protocol (src/call_protocol.rs). What their callers and callbacks can
// see must not change: strictness, receivers, exceptions and call depth.
function check(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + String(actual) + ' !== ' + String(expected));
}
var global = this;

function sloppyUse() {
  new Map([[1, 2]]); decodeURIComponent('%41'); JSON.stringify({ a: 1 }); Promise.resolve(1);
  implicitSloppy = 1;
  return this === global;
}
function strictUse() {
  'use strict';
  new Map([[1, 2]]); decodeURIComponent('%41'); JSON.stringify({ a: 1 }); Promise.resolve(1);
  var thrown = false;
  try { implicitStrict = 1; } catch (e) { thrown = e instanceof ReferenceError; }
  return thrown && this === undefined;
}
for (var i = 0; i < 20; i++) {
  check(sloppyUse(), true, 'sloppy caller');
  check(strictUse(), true, 'strict caller');
}
check(global.implicitSloppy, 1, 'sloppy assignment after a native');

// Callbacks run with their own strictness, whoever called the native.
var seen = [];
var sloppyTarget = { toJSON: function () { fromSloppyCallback = 1; seen.push(typeof this); return 1; } };
var strictTarget = {
  toJSON: function () {
    'use strict';
    try { fromStrictCallback = 1; seen.push('assigned'); } catch (e) { seen.push(e.name); }
    return 2;
  }
};
function strictStringify(value) { 'use strict'; return JSON.stringify(value); }
function sloppyStringify(value) { return JSON.stringify(value); }
check(strictStringify([sloppyTarget, strictTarget]), '[1,2]', 'strict caller of callbacks');
check(sloppyStringify([sloppyTarget, strictTarget]), '[1,2]', 'sloppy caller of callbacks');
check(seen.join(), 'object,ReferenceError,object,ReferenceError', 'callback contexts');

// A throwing native or callback leaves the caller's strictness and depth.
function throws(f, type, label) {
  try { f(); } catch (e) { check(e instanceof type, true, label); return; }
  throw new Error(label + ': nothing thrown');
}
for (var j = 0; j < 30000; j++) {
  try { decodeURIComponent('%'); } catch (e) { if (!(e instanceof URIError)) throw e; }
  try { JSON.stringify({ toJSON: function () { throw 7; } }); } catch (e) { if (e !== 7) throw e; }
}
(function () {
  'use strict';
  throws(function () { decodeURIComponent('%'); }, URIError, 'malformed URI');
  throws(function () { undeclaredAfterThrow = 1; }, ReferenceError, 'strictness after a throw');
})();

// Recursion through a native still reaches the depth limit, and recovers.
function recurse() { return JSON.stringify({ toJSON: recurse }); }
for (var k = 0; k < 3; k++) throws(recurse, RangeError, 'recursion through a native');
check(sloppyUse(), true, 'after the depth limit');

// Functions made in one call context keep their own when a job runs them.
var order = [];
(function () {
  'use strict';
  new Promise(function (resolve) { order.push(this === undefined); resolve('a'); })
    .then(function (value) { order.push(value, this === undefined); throw new TypeError('b'); })
    .catch(function (e) { order.push(e instanceof TypeError); })
    .finally(function () { order.push(arguments.length); });
})();
Promise.resolve().then(function () { order.push(this === global); });
(async function () { await null; order.push(this === global); })();
setTimeout(function () { console.log(order.join()); }, 0);
