// Ordinary sloppy functions own undefined `arguments` and `caller` properties,
// so reading them does not throw. Strict functions still inherit the throwing
// accessors from Function.prototype.
function check(value, label) { if (!value) throw new Error(label); }
function gNonStrict() { return gNonStrict.caller; }
function f() { return gNonStrict(); }
function foo() { 'use strict'; f(); }
foo();
check(gNonStrict.caller === undefined, 'sloppy caller reads as undefined');
check(f.arguments === undefined, 'sloppy arguments reads as undefined');
var keys = Object.getOwnPropertyNames(function q() {}).join();
check(keys === 'length,name,arguments,caller,prototype', 'sloppy own keys: ' + keys);
var threw = false;
try { (function () { 'use strict'; return 0; }).caller; } catch (error) { threw = error instanceof TypeError; }
check(threw, 'strict function caller throws TypeError');
