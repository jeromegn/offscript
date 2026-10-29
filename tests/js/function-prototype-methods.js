// Built-in methods of Function.prototype have their own length and name, no
// prototype, and toString rejects a non-function receiver.
function check(value, label) { if (!value) throw new Error(label); }
check(Function.prototype.toString.length === 0, 'toString length');
check(Function.prototype.call.length === 1, 'call length');
check(Function.prototype.apply.length === 2, 'apply length');
check(Function.prototype.bind.length === 1, 'bind length');
check(Function.prototype.call.name === 'call', 'call name');
check(Function.prototype.toString.name === 'toString', 'toString name');
check(!Function.prototype.call.hasOwnProperty('prototype'), 'call has no prototype');
var keys = Object.getOwnPropertyNames(Function.prototype.bind).join();
check(keys === 'length,name', 'bind own keys: ' + keys);
var threw = false;
try { Function.prototype.toString.call({}); } catch (error) { threw = error instanceof TypeError; }
check(threw, 'toString on non-function throws TypeError');
check(typeof Function.prototype.toString.call(function f() {}) === 'string', 'toString on function');
