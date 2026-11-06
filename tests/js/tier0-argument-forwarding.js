function eq(actual, expected) { if (actual !== expected) throw new Error(actual + ' != ' + expected); }
function typeError(body) {
    var caught = false;
    try { body(); } catch (error) { caught = error.name === 'TypeError'; }
    eq(caught, true);
}
var receiver = { base: 10 };
function target(a, b) { return this.base + a + b; }
var originalApply = target.apply;
function forward() { return target.apply(receiver, arguments); }
eq(forward(1, 2), 13);
var retained;
target.apply = function (thisArg, args) {
    eq(this, target); eq(thisArg, receiver); eq(Array.isArray(args), false);
    eq(args.length, 2); eq(Object.keys(args).join(), '0,1');
    var descriptor = Object.getOwnPropertyDescriptor(args, 'length');
    eq(descriptor.enumerable, false); eq(descriptor.writable, true); eq(descriptor.configurable, true);
    args[0] = 40; retained = args;
    target.apply = originalApply;
    return target.apply(thisArg, args);
};
eq(forward(1, 2), 52); eq(retained[0], 40); eq(retained[1], 2);
eq(forward(3, 4), 17); eq(retained[0], 40);
var trace = '';
Object.defineProperty(target, 'apply', { get: function () {
    trace += 'A'; receiver = { base: 20 }; return originalApply;
}, configurable: true });
eq(forward(1, 2), 23); eq(trace, 'A');
var custom = function (thisArg, args) {
    eq(this, target); eq(thisArg.base, 30); retained = args;
    return args[0] * 10 + args[1];
};
Object.defineProperty(target, 'apply', { get: function () {
    trace += 'B'; receiver = { base: 30 }; return custom;
}, configurable: true });
trace = ''; eq(forward(5, 6), 56); eq(trace, 'B'); eq(retained.length, 2);
Object.defineProperty(target, 'apply', { value: originalApply, writable: true, configurable: true });
var holder = {};
Object.defineProperty(holder, 'target', { get: function () { trace += 'T'; return target; } });
function indirect() { return holder.target.apply(receiver, arguments); }
trace = ''; eq(indirect(2, 3), 35); eq(trace, 'T');

// Forwarding wrappers can capture their targets and be used as constructors.
function make(value) { return function () { return value.apply(receiver, arguments); }; }
eq(make(target)(4, 5), 39);
function Wrapped() { this.initialize.apply(this, arguments); }
Wrapped.prototype.initialize = function (n) { this.value = n; };
eq(new Wrapped(42).value, 42);
function getArguments() { return arguments; }
function escape() { return getArguments.apply(null, arguments); }
var first = escape(10, 20), second = escape(30, 40);
first[0] = 99; eq(second[0], 30); eq(first[1], 20);
var calls = 0;
function emptyTarget() { calls++; return arguments.length; }
function emptyForward() { return emptyTarget.apply(null, arguments); }
eq(emptyForward(), 0); eq(calls, 1);

// A method with the spelling 'apply' may be anything; only the builtin is fast.
var plain = { apply: function (thisArg, args) { eq(this, plain); return args.length; } };
function borrowed() { return plain.apply(null, arguments); }
eq(borrowed(1, 2, 3), 3);
plain.apply = originalApply; typeError(function () { borrowed(1); });
target.apply = 7; typeError(function () { forward(1, 2); });
var absent = null, reads = 0;
Object.defineProperty(holder, 'receiver', { get: function () { reads++; return receiver; } });
function missing() { return absent.apply(holder.receiver, arguments); }
typeError(function () { missing(1); }); eq(reads, 0);
target.apply = originalApply;

// Non-eligible forms retain the ordinary path.
function named(a, b) { return target.apply(receiver, arguments); }
eq(named(1, 2), 33);
function usesArguments() { var saved = arguments; return target.apply(receiver, saved); }
eq(usesArguments(1, 2), 33);
function laterRead() { var result = target.apply(receiver, arguments); return result + arguments.length; }
eq(laterRead(1, 2), 35);
// Exercise each shape after promotion, including both arguments.callee modes.
for (var round = 0; round < 5; round++) {
    eq(forward(1, 2), 33);
    eq(new Wrapped(40 + round).value, 40 + round);
    eq(escape(round)[0], round);
}
function strictForward() { 'use strict'; return target.apply(receiver, arguments); }
for (var round = 0; round < 5; round++) eq(strictForward(1, 2), 33);
target.apply = function (thisArg, args) { return args; };
var sloppySaved = forward(7, 8), strictSaved = strictForward(9, 10);
eq(sloppySaved.callee, forward);
var sloppyDescriptor = Object.getOwnPropertyDescriptor(sloppySaved, 'callee');
eq(sloppyDescriptor.writable, true);
eq(sloppyDescriptor.configurable, true);
var strictDescriptor = Object.getOwnPropertyDescriptor(strictSaved, 'callee');
eq(typeof strictDescriptor.get, 'function');
eq(strictDescriptor.configurable, false);
typeError(function () { return strictSaved.callee; });
sloppySaved[0] = 100;
eq(strictSaved[0], 9);
target.apply = originalApply;
eq(forward(1, 2), 33);
print('tier0 argument forwarding ok');
