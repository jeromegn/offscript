// CreateIterResultObject defines `value` before `done`, as own data
// properties, for every generator completion path.
function check(value, label) { if (!value) throw new Error(label); }
function keys(result) { return Object.keys(result).join(); }

function* g() { var sent = yield 1; return sent; }
var it = g();
check(JSON.stringify(it.next()) === '{"value":1,"done":false}', 'yield result');
check(JSON.stringify(it.next(2)) === '{"value":2,"done":true}', 'return result');
check(JSON.stringify(it.next()) === '{"done":true}', 'completed result');
check(keys(it.next()) === 'value,done', 'completed keys');
check(keys(g().return(3)) === 'value,done', 'return before start');
var started = g();
started.next();
check(keys(started.return(4)) === 'value,done', 'return while suspended');

function* thrower() { try { yield 1; } catch (error) { yield error; } }
var t = thrower();
t.next();
check(JSON.stringify(t.throw('e')) === '{"value":"e","done":false}', 'yield after throw');

// The properties are defined, not assigned: inherited setters do not run.
var setterCalls = 0;
function setter() {
  // Descriptors without a prototype, so the inherited `value` accessor is
  // not mistaken for a descriptor field.
  var descriptor = Object.create(null);
  descriptor.set = function () { setterCalls++; };
  descriptor.configurable = true;
  return descriptor;
}
Object.defineProperty(Object.prototype, 'value', setter());
Object.defineProperty(Object.prototype, 'done', setter());
var r = g().next();
delete Object.prototype.value;
delete Object.prototype.done;
check(setterCalls === 0, 'no inherited setter calls');
check(r.value === 1 && r.done === false, 'own data properties');
var descriptor = Object.getOwnPropertyDescriptor(r, 'value');
check(descriptor.writable && descriptor.enumerable && descriptor.configurable, 'data descriptor');

// Generator results share the shape of the built-in iterators' results.
check(keys([5][Symbol.iterator]().next()) === keys(g().next()), 'same key order as array iterators');
console.log('generator result order ok');
