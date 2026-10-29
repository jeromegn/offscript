// A sloppy function that uses `this` sees a nullish receiver as the global
// object and a primitive as its wrapper; a strict function sees it unchanged.
function check(value, label) { if (!value) throw new Error(label); }
function receiver() { return this; }
function kind() { return typeof this; }
check(kind() === 'object', 'direct call with no receiver: ' + kind());
check(kind.call() === 'object', 'call with undefined receiver');
check(kind.apply(null) === 'object', 'apply with null receiver');
check(kind.call(5) === 'object', 'call with a primitive receiver is boxed');
check(receiver() === globalThis, 'direct call returns the global object');
var o = { m: function () { return function () { return this; }; } };
check(o.m()() === globalThis, 'nested ordinary function gets its own receiver');
function strictKind() { 'use strict'; return typeof this; }
check(strictKind() === 'undefined', 'strict direct call keeps undefined');
check(strictKind.call(5) === 'number', 'strict call keeps a primitive');
