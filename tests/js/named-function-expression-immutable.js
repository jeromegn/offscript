// The self-name binding of a named function expression is immutable: a sloppy
// write is ignored, a strict write throws a TypeError.
function check(value, label) { if (!value) throw new Error(label); }
var calls = 0;
var ref = function BindingIdentifier() {
  calls++;
  BindingIdentifier = 1;
  return BindingIdentifier;
};
check(ref() === ref, 'sloppy write to self-name is ignored');
check(calls === 1, 'function invoked once');
var strictRef = function f() {
  'use strict';
  try { f = 1; } catch (error) { return error instanceof TypeError; }
  return false;
};
check(strictRef() === true, 'strict write to self-name throws TypeError');
