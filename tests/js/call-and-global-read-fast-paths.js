// Calls take an inlinable entry path and top-level functions read global
// var/function bindings through the slot caches; every other case must keep
// the complete semantics.
function check(value, label) { if (!value) throw new Error(label); }

var notCallable = 5, threw = null;
function callIt(f) { return f(); }
try { callIt(notCallable); } catch (error) { threw = error; }
check(threw instanceof TypeError, 'calling a non-function throws a TypeError');
try { callIt(undefined); } catch (error) { threw = error; }
check(threw instanceof TypeError, 'calling undefined throws a TypeError');

var counter = 1;
function readCounter() { return counter; }
for (var i = 0; i < 100; i++) check(readCounter() === counter, 'cached global read ' + i);
counter = 'changed';
check(readCounter() === 'changed', 'global write is visible to cached reads');
globalThis.counter = 42;
check(readCounter() === 42, 'global object write is visible to cached reads');

Object.defineProperty(globalThis, 'viaGetter', { get: function () { return 'getter'; }, configurable: true });
function readGetter() { return viaGetter; }
check(readGetter() === 'getter' && readGetter() === 'getter', 'accessor-backed global');
Object.defineProperty(globalThis, 'viaGetter', { value: 'data', configurable: true, writable: true });
check(readGetter() === 'data', 'accessor replaced by data property');

let shadow = 'lexical';
function readShadow() { return shadow; }
check(readShadow() === 'lexical', 'global lexical binding');
function readIsNaN() { return typeof isNaN; }
check(readIsNaN() === 'function', 'builtin global');
var missing = false;
function readUndeclared() { return undeclaredGlobalName; }
try { readUndeclared(); } catch (error) { missing = error instanceof ReferenceError; }
check(missing, 'unresolvable global throws a ReferenceError');
print('call and global read fast paths ok');
