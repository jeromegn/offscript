function check(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + actual);
}
function Point(a, b, c, d) {
  this.values = [a, b, c, d];
  this.target = new.target;
}
var receiver = {wrong: true};
for (var prefix = 0; prefix <= 5; prefix++) {
  var bound;
  switch (prefix) {
    case 0: bound = Point.bind(receiver); break;
    case 1: bound = Point.bind(receiver, 10); break;
    case 2: bound = Point.bind(receiver, 10, 11); break;
    case 3: bound = Point.bind(receiver, 10, 11, 12); break;
    case 4: bound = Point.bind(receiver, 10, 11, 12, 13); break;
    default: bound = Point.bind(receiver, 10, 11, 12, 13, 14);
  }
  for (var actual = 0; actual <= 5; actual++) {
    var args = [20, 21, 22, 23, 24].slice(0, actual);
    for (var repeat = 0; repeat < 3; repeat++) {
      var p;
      // Fixed-arity syntax exercises the scalar entry; spread retains the
      // independent generic ABI as a comparison.
      switch (actual) {
        case 0: p = new bound(); break;
        case 1: p = new bound(20); break;
        case 2: p = new bound(20, 21); break;
        case 3: p = new bound(20, 21, 22); break;
        case 4: p = new bound(20, 21, 22, 23); break;
        default: p = new bound(20, 21, 22, 23, 24);
      }
      var generic = new bound(...args);
      check(p.values.join(), generic.values.join(), 'prefix/order ' + prefix + '/' + actual);
      check(p.target, Point, 'new.target substitution');
      check(Object.getPrototypeOf(p), Point.prototype, 'prototype');
      check(p.wrong, undefined, 'bound receiver ignored');
    }
  }
}
var nested = Point.bind(receiver, 1).bind(receiver, 2).bind(receiver, 3);
var point = new nested(4);
check(point.values.join(), '1,2,3,4', 'nested prefixes');
check(point.target, Point, 'nested new.target');
var saved = [];
function Args(a, b, c, d) {
  saved.push(arguments);
  a = 99;
  this.first = arguments[0];
  this.length = arguments.length;
}
var boundArgs = Args.bind(receiver, 1);
check(new boundArgs(2, 3, 4).first, 99, 'mapped arguments');
check(new boundArgs(5).length, 2, 'actual count');
saved[0][1] = 77;
check(saved[1][1], 5, 'escaping arguments independence');
function StrictArgs(a) { 'use strict'; this.args = arguments; a = 99; this.first = arguments[0]; }
var StrictBound = StrictArgs.bind(receiver, 7);
var strictA = new StrictBound(8), strictB = new StrictBound(9);
check(strictA.first, 7, 'strict arguments do not alias');
strictA.args[1] = 88;
check(strictB.args[1], 9, 'strict argument snapshots');
var fromCall = {seen: 0};
function Called(a) { this.seen += a; return this.seen; }
var called = Called.bind(fromCall, 3);
check(called(), 3, 'ordinary bound receiver');
check(called(), 6, 'ordinary bound receiver again');
class Base { constructor(x) { this.x = x; this.target = new.target; } }
class Derived extends Base { constructor(x) { super(x); this.derived = true; } }
var BoundDerived = Derived.bind(receiver, 42).bind(receiver);
var derived = new BoundDerived();
check(derived.x, 42, 'derived prefix');
check(derived.target, Derived, 'derived new.target');
check(derived.derived, true, 'derived receiver');
function Replacement() { return {replacement: true}; }
check(new (Replacement.bind(receiver, 1))().replacement, true, 'object return');
var effects = [];
function Throws(a, b) { effects.push(a, b); throw new RangeError('bound'); }
var ThrowsBound = Throws.bind(receiver, 1);
var caught = 0;
for (var i = 0; i < 3; i++) {
  try { new ThrowsBound((effects.push('arg'), 2)); } catch (e) { caught += e instanceof RangeError; }
}
check(caught, 3, 'exceptions');
check(effects.join(), 'arg,1,2,arg,1,2,arg,1,2', 'argument effects');
console.log('scalar bound construction ok');
