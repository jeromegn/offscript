function check(value, label) { if (!value) throw new Error(label); }
function throwsType(fn, label) {
  try { fn(); } catch (error) { check(error instanceof TypeError, label + ' is a TypeError'); return; }
  throw new Error(label + ' should throw');
}

// TypedArray.prototype.toString is the same function as Array.prototype.toString.
check(Int8Array.prototype.toString === Array.prototype.toString, 'toString identity');
check(new Int8Array([1, 2]).toString() === '1,2', 'toString value');
check([1, 2].toString() === '1,2', 'Array toString unchanged');
throwsType(function () { Array.prototype.toString.call(undefined); }, 'toString on undefined');

// toString dispatches through the receiver's join.
var joinCalls = 0;
var custom = new Int8Array([1]);
custom.join = function () { joinCalls++; return 'custom'; };
check(custom.toString() === 'custom' && joinCalls === 1, 'toString uses own join');

// A detached view makes join throw, so toString does too.
throwsType(function () {
  var detached = new Int8Array(1);
  var ab = detached.buffer;
  ab.transfer();
  detached.toString();
}, 'toString on a detached view');
