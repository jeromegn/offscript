// Built-ins whose bodies cannot read the strictness are called directly from
// strict and sloppy code alike (src/call_protocol.rs, AGNOSTIC), and the
// errors the runtime makes do not depend on the caller's strictness.
function check(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + String(actual) + ' !== ' + String(expected));
}
function throwsType(f, label) {
  try { f(); } catch (e) { check(e instanceof TypeError, true, label); return e; }
  throw new Error(label + ': no TypeError');
}
var global = this;

function sloppyCalls(s, a, m) {
  return s.charCodeAt(1) + s.indexOf('c') + Math.floor(2.5) + Math.imul(3, 4) + a.indexOf(2) + m.get('k') + a.push(9);
}
function strictCalls(s, a, m) {
  'use strict';
  return s.charCodeAt(1) + s.indexOf('c') + Math.floor(2.5) + Math.imul(3, 4) + a.indexOf(2) + m.get('k') + a.push(9);
}
for (var i = 0; i < 20; i++) {
  check(sloppyCalls('abc', [1, 2], new Map([['k', 1]])), 98 + 2 + 2 + 12 + 1 + 1 + 3, 'sloppy built-in calls');
  check(strictCalls('abc', [1, 2], new Map([['k', 1]])), 98 + 2 + 2 + 12 + 1 + 1 + 3, 'strict built-in calls');
}

// The caller's strictness is unchanged after a built-in returns or throws.
function sloppyAfter() {
  'abc'.charCodeAt(0);
  undeclaredAfterBuiltin = 1;
  return global.undeclaredAfterBuiltin;
}
check(sloppyAfter(), 1, 'sloppy assignment to an undeclared name after a built-in');
(function () {
  'use strict';
  'abc'.charCodeAt(0);
  throwsType(function () { 'use strict'; Object.freeze([1]).push(2); }, 'strict push to a frozen array');
  var thrown = false;
  try { undeclaredStrict = 1; } catch (e) { thrown = e instanceof ReferenceError; }
  check(thrown, true, 'strict assignment to an undeclared name after a built-in');
  try { String.prototype.charCodeAt.call(null, 0); } catch (e) { check(e instanceof TypeError, true, 'strict null receiver'); }
  thrown = false;
  try { undeclaredStrict2 = 1; } catch (e) { thrown = e instanceof ReferenceError; }
  check(thrown, true, 'strictness after a built-in threw');
})();

// Built-ins called from strict code call back into sloppy code, and back.
var receivers = [];
[1].forEach(function () { receivers.push(this === global); });
(function () {
  'use strict';
  [1].forEach(function () { receivers.push(this === undefined); });
  [1].forEach(function () { receivers.push(this === global); }.bind(global));
})();
check(receivers.join(), 'true,true,true', 'callback receivers');
var sloppyCallback = function (x) { implicitFromCallback = x; return x; };
(function () {
  'use strict';
  check([5].map(sloppyCallback)[0], 5, 'sloppy callback from a strict caller');
})();
check(global.implicitFromCallback, 5, 'the sloppy callback ran sloppy');

// Errors made by the runtime keep their constructor, whatever the strictness
// of the code that caused them; a read-only constructor on the prototype is
// not assigned in either.
function typeErrorOf(f) { try { f(); } catch (e) { return e; } }
var sloppyError = typeErrorOf(function () { null.x; });
var strictError = typeErrorOf(function () { 'use strict'; null.x; });
check(sloppyError.constructor, TypeError, 'sloppy runtime error constructor');
check(strictError.constructor, TypeError, 'strict runtime error constructor');
Object.defineProperty(TypeError.prototype, 'constructor', { value: TypeError, writable: false, configurable: true });
sloppyError = typeErrorOf(function () { null.x; });
strictError = typeErrorOf(function () { 'use strict'; null.x; });
check(sloppyError instanceof TypeError, true, 'sloppy error with a read-only constructor');
check(strictError instanceof TypeError, true, 'strict error with a read-only constructor');
check(strictError.constructor, TypeError, 'inherited constructor');
var builtinError = typeErrorOf(function () { 'use strict'; String.prototype.charCodeAt.call(undefined); });
check(builtinError instanceof TypeError, true, 'built-in error from strict code with a read-only constructor');
print('ok');
