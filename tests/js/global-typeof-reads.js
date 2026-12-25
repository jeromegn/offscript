// `typeof name` starts at the global environment when no scope of the script
// binds the name, and shares the global read cache with plain reads
// (oxc_read, fs_global_typeof). A name without a binding is undefined, and
// each change below must be seen by a site that already ran.
function check(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + String(actual) + ' !== ' + String(expected));
}
function attempt(f) { try { return f(); } catch (error) { return error.constructor.name; } }

// The site sits below several environments that hold other names.
function nest(a) {
  let b = a;
  return function (c) {
    let d = c;
    return function () { return [b, d, typeof absentName].pop(); };
  };
}
var typeofAbsent = nest(1)(2);
function readAbsent() { return absentName; }
function both(kind, value, label) {
  for (var i = 0; i < 3; i++) {
    check(typeofAbsent(), kind, 'typeof ' + label);
    check(attempt(readAbsent), value, 'read ' + label);
    check(typeofAbsent(), kind, 'typeof after a read, ' + label);
  }
}

both('undefined', 'ReferenceError', 'absent');
globalThis.absentName = 1;
both('number', 1, 'added');
globalThis.absentName = 'text';
both('string', 'text', 'written');
globalThis.absentName = undefined;
both('undefined', undefined, 'own undefined');
delete globalThis.absentName;
both('undefined', 'ReferenceError', 'deleted');

// Accessors run once per evaluation, whether own or inherited.
var gets = 0, receiver;
var accessor = { get: function () { gets++; receiver = this; return 'got'; }, configurable: true };
[globalThis, Object.prototype].forEach(function (holder) {
  Object.defineProperty(holder, 'absentName', accessor);
  gets = 0;
  both('string', 'got', 'accessor');
  check(gets, 9, 'one get per evaluation');
  check(receiver, globalThis, 'receiver');
  delete holder.absentName;
  both('undefined', 'ReferenceError', 'accessor deleted');
});

// A data property that a cached site read becomes an accessor, and back.
globalThis.absentName = 1;
both('number', 1, 'data');
Object.defineProperty(globalThis, 'absentName', accessor);
both('string', 'got', 'data to accessor');
Object.defineProperty(globalThis, 'absentName', { value: 2, writable: true, configurable: true });
both('number', 2, 'accessor to data');
delete globalThis.absentName;

// An inherited value, then an own property over it.
Object.prototype.absentName = true;
both('boolean', true, 'inherited');
globalThis.absentName = 3;
both('number', 3, 'own over inherited');
delete globalThis.absentName;
both('boolean', true, 'inherited again');
delete Object.prototype.absentName;
both('undefined', 'ReferenceError', 'inherited deleted');

// Global lexical bindings: TDZ throws, also for typeof.
function typeofLet() { return typeof laterLet; }
function typeofConst() { return typeof laterConst; }
for (var i = 0; i < 3; i++) check(attempt(typeofLet) + attempt(typeofConst), 'ReferenceErrorReferenceError', 'TDZ');
let laterLet;
const laterConst = null;
for (var i = 0; i < 3; i++) check(typeofLet() + typeofConst(), 'undefinedobject', 'initialized');
laterLet = function () {};
check(typeofLet(), 'function', 'let written');

// A name that some other scope binds keeps its scope walk.
function outer(shared) { return function () { return typeof shared; }; }
function typeofShared() { return typeof shared; }
check(outer(1)() + typeofShared(), 'numberundefined', 'bound elsewhere');
globalThis.shared = 'global';
check(outer(1)() + typeofShared(), 'numberstring', 'bound elsewhere and globally');
delete globalThis.shared;
check(typeofShared(), 'undefined', 'bound elsewhere, global deleted');
function captured() {
  var read = function () { return typeof inTdz; };
  var early = attempt(read);
  let inTdz = 1;
  return early + read();
}
check(captured(), 'ReferenceErrornumber', 'captured TDZ');
check((function () { return typeof arguments; })(), 'object', 'arguments');

// `with` and direct eval, in scripts of their own: either one turns the
// proof off for the code that it can affect.
var body = `
  var scope = {};
  with (scope) {
    var read = function () { return typeof dynamicName; };
    check(read(), 'undefined', 'with, absent');
    globalThis.dynamicName = 1;
    check(read(), 'number', 'with, global');
    scope.dynamicName = 'text';
    check(read(), 'string', 'with, own');
    scope[Symbol.unscopables] = { dynamicName: true };
    check(read(), 'number', 'with, unscopable');
    delete globalThis.dynamicName;
    check(read(), 'undefined', 'with, deleted');
  }
  return 'ok';
`;
var evalBody = `
  function added(code) {
    var read = function () { return typeof evalName; };
    var before = read();
    eval(code);
    return before + read();
  }
  check(added('var evalName = 1'), 'undefinednumber', 'eval adds a var');
  check(added(''), 'undefinedundefined', 'eval adds nothing');
  return 'ok';
`;
if (typeof globalThis.eval === 'function') {
  [body, evalBody].forEach(function (source) {
    var make = null;
    try { make = new Function('check', source); } catch (error) { make = null; }
    if (make !== null) check(make(check), 'ok', 'dynamic scopes');
  });
}
print('global typeof reads ok');
