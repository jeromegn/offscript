function check(actual, expected) {
  if (actual !== expected) throw new Error(String(actual) + ' != ' + String(expected));
}
var startupTrace = '';
var startupGet;
var startupSet;
(function (seed) {
  'use strict';
  let value = seed;
  function read() { return value; }
  function write(next) { value = next; return read(); }
  startupGet = read;
  startupSet = write;
  startupTrace += 'direct';
  check(this, undefined);
})(3);
check(startupGet(), 3);
check(startupSet(7), 7);
check(startupGet(), 7);

var startupReceiver = { offset: 10 };
(function (seed) {
  'use strict';
  var value = seed;
  function read(delta) { return value + delta; }
  function make(delta) { return function () { return read(delta); }; }
  var callback = make(this.offset);
  value++;
  check(callback(), 15);
  startupTrace += ',call';
}).call(startupReceiver, 4);
(function (first, second) {
  function total() { return first + second; }
  arguments[0] = 8;
  check(total(), 11);
  startupTrace += ',apply';
}).apply(null, [2, 3]);

// Child packets from the wrapper's summary must keep lexical ownership,
// function-expression names, escaped names and inherited strictness.
(function () {
  'use strict';
  let value = 5;
  function factory(seed) {
    let value = seed;
    return function named(delta) { value += delta; return [value, named]; };
  }
  var update = factory(20);
  var result = update(2);
  check(result[0], 22);
  check(result[1], update);
  check(update(3)[0], 25);
  check(value, 5);
  function escaped(\u0061) { return a + value; }
  check(escaped(2), 7);
  function receiver() { return this; }
  check(receiver(), undefined);
  startupTrace += ',scope';
})();

var startupNamed = (function namedStartup(seed) {
  function read() { return seed; }
  check(read(), 6);
  check(namedStartup.name, 'namedStartup');
  return namedStartup;
})(6);
check(startupNamed.name, 'namedStartup');
check(startupNamed.toString().indexOf('function namedStartup(seed)') === 0, true);

// Merely parsing a function eagerly cannot invoke it. The apparent call
// after this argument belongs to the value returned by passthrough.
check((function passthrough(callback) { return function (x) { return x; }; })(
  function cold() { throw new Error('cold callback executed'); }
)(17), 17);
var savedStartup = (function notInvoked() { throw new Error('not invoked'); });
check(savedStartup.name, 'notInvoked');
check(savedStartup.toString().indexOf('not invoked') >= 0, true);

// Comments between the wrapper and call exercise the deferred fallback.
(function (x) {
  function child() { return x; }
  check(child(), 9);
}) /* retain the ordinary parser path */ (9);

// Keep invalid-source checks available to dynamic hosts while allowing the
// ordinary whole-module regression to run without eval support.
if (typeof globalThis.eval === 'function') {
  for (var invalid of [
    '(function(){ "use strict"; function child(a,a) {} })()',
    '(function(){ let x; let x; })()',
    '(function(){ const x = 1; function child(){ return x; } break; })()'
  ]) {
    try { globalThis.eval(invalid); throw new Error('accepted invalid startup'); }
    catch (error) { check(error.name, 'SyntaxError'); }
  }
}
check(startupTrace, 'direct,call,apply,scope');
print('tier0 startup invocations ok');
