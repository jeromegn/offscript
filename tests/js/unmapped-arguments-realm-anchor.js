function same(actual, expected) {
  if (!Object.is(actual, expected)) throw new Error('arguments mismatch');
}
function strict(value) { 'use strict'; return arguments; }
function nonsimple(value = 1) { return arguments; }
function sloppy(value) { return arguments; }
var strictArgs = strict(7), defaultArgs = nonsimple(8), sloppyArgs = sloppy(9);
var poison = Object.getOwnPropertyDescriptor(Function.prototype, 'caller').get;
for (var args of [strictArgs, defaultArgs]) {
  same(args[0], args === strictArgs ? 7 : 8);
  var descriptor = Object.getOwnPropertyDescriptor(args, 'callee');
  same(descriptor.get, poison); same(descriptor.set, poison);
  same(descriptor.configurable, false); same(descriptor.enumerable, false);
  try { args.callee; throw new Error('missing callee throw'); }
  catch (error) { same(error instanceof TypeError, true); }
  same(args[Symbol.iterator], Array.prototype.values);
}
same(sloppyArgs.callee, sloppy);
var kept = [];
function make(value) {
  var payload = new Uint8Array(65536);
  payload[0] = value;
  function capture(input) {
    'use strict';
    if (payload[0] !== value) throw new Error('lost closure');
    return arguments;
  }
  return capture(value);
}
for (var i = 0; i < 32; i++) kept.push(make(i));
JAWSM.collectGarbage();
for (var i = 0; i < kept.length; i++) {
  same(kept[i][0], i);
  same(Object.getOwnPropertyDescriptor(kept[i], 'callee').get, poison);
}
print('unmapped arguments anchors ok');
