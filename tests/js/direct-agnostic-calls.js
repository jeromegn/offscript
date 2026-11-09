function directCheck(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + actual + ' !== ' + expected);
}
var directToken = {};
function directStrict(value) { 'use strict'; return value; }
function directSloppy(value) { return value; }
function directSloppyCaller(value) { return directStrict(value); }
function directStrictCaller(value) { 'use strict'; return directSloppy(value); }
function directStrictThis() { 'use strict'; return this; }
function directSloppyThis() { return this; }
function directReceiverCaller() { 'use strict'; return directSloppyThis(); }
function directStrictReceiverCaller() { return directStrictThis(); }
function directStrictThrow(value) { 'use strict'; if (value) throw value; return 42; }
function directCatch(value) { try { return directStrictThrow(value); } catch (error) { return error; } }
function directStrictFactory(value) { 'use strict'; return function () { return value; }; }
function directFactoryCaller(value) { return directStrictFactory(value); }
function directNumber(value) { 'use strict'; return value * 2; }
function directNumberCaller(value) { return directNumber(value) + 1; }
// A marked but context-sensitive function must retain the strictness switch.
var directWritable = {};
Object.defineProperty(directWritable, 'x', { value: 1, writable: false });
function directSensitive(value) { directWritable.x = value; return directWritable.x; }
function directSensitiveCaller(value) { 'use strict'; return directSensitive(value); }
for (var directIteration = 0; directIteration < 5; directIteration++) {
  directCheck(directSloppyCaller(directToken), directToken, 'sloppy to strict identity');
  directCheck(directStrictCaller(directToken), directToken, 'strict to sloppy identity');
  directCheck(directReceiverCaller(), globalThis, 'sloppy receiver normalization');
  directCheck(directStrictReceiverCaller(), undefined, 'strict receiver');
  directCheck(directCatch(directToken), directToken, 'throw identity');
  directCheck(directCatch(null), 42, 'budget restored');
  directCheck(directFactoryCaller(directToken)(), directToken, 'closure environment');
  directCheck(directNumberCaller(3.5), 8, 'numeric arguments and returns');
  directCheck(directSensitiveCaller(2), 1, 'context-sensitive fallback');
}
var directSaved = directStrict;
directStrict = function (value) { return arguments.length + value; };
directCheck(directSloppyCaller(7), 8, 'replacement observes arguments');
directStrict = directSaved.bind(null, directToken);
directCheck(directSloppyCaller(7), directToken, 'bound replacement');
directStrict = new Proxy(directSaved, { apply: function (target, receiver, args) { return args[0] + 10; } });
directCheck(directSloppyCaller(7), 17, 'proxy replacement');
directStrict = null;
var directThrew = false;
try { directSloppyCaller(7); } catch (error) { directThrew = error instanceof TypeError; }
directCheck(directThrew, true, 'non-callable replacement');
directStrict = directSaved;
directCheck(directSloppyCaller(directToken), directToken, 'restored target');
// A function from one scalar body can carry different captured environments.
function makeDirectCaptured(token) {
  function directCaptured() { 'use strict'; return token; }
  return directCaptured;
}
function directCapturedCaller() { return directCaptured(); }
globalThis.directCaptured = makeDirectCaptured(11);
directCheck(directCapturedCaller(), 11, 'first captured scope');
globalThis.directCaptured = makeDirectCaptured(22);
directCheck(directCapturedCaller(), 22, 'second captured scope');
print('direct agnostic calls ok');
