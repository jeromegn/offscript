function check(actual, expected, label) {
    if (actual !== expected) throw new Error(label + ': ' + actual + ' !== ' + expected);
}

// The enclosing factory is deferred first. Its returned closures must keep the
// same cells when the factory's body is compiled separately.
function factory(seed) {
    var value = seed;
    return {
        read: function namedRead() { return value; },
        bump: function (delta) { value += delta; return value; },
        arrow: (delta = 1) => value + delta,
        get current() { return value; },
        set current(next) { value = next; }
    };
}
var first = factory(40), second = factory(10);
check(first.bump(2), 42, 'capture write');
check(first.read(), 42, 'capture read');
check(first.arrow(), 43, 'arrow default');
first.current = 50;
check(first.current, 50, 'accessor capture');
check(second.read(), 10, 'independent factory');
check(first.read.name, 'namedRead', 'named expression');
check(first.arrow.length, 0, 'default length');
check(first.read === second.read, false, 'closure identity');

function mapped(a) {
    return function () { arguments; return ++a; };
}
check(mapped(20)(), 21, 'nested arguments');
function lexical(a) {
    return () => this.base + arguments[0];
}
check(lexical.call({base: 40}, 2)(), 42, 'lexical arguments and this');

// A declaration's name remains the global binding after promotion.
function replaceable(n) { return n ? replaceable(0) : 11; }
var oldReplaceable = replaceable;
replaceable = function () { return 42; };
check(oldReplaceable(1), 42, 'global declaration recursion');
var self = function stable(n) { return n ? stable(0) : 17; };
check(self(1), 17, 'named expression recursion');

// The method key runs during creation, while its source includes that key.
var keyCalls = 0;
var computed = {[(++keyCalls, 'method')](a, b = 1) { return a + b; }};
check(keyCalls, 1, 'computed key once');
check(computed.method(41), 42, 'computed method');
var overlapping = {[(function keyFactory() {
    return function deferredKey() { return 'overlap'; };
})()()](x) { return x + 1; }};
check(overlapping.overlap(41), 42, 'computed key closure outside deferred body');
check(computed.method.length, 1, 'method length');
check(computed.method.toString().indexOf("[(++keyCalls, 'method')]"), 0, 'method source');
check(Object.prototype.hasOwnProperty.call(computed.method, 'prototype'), false, 'method constructibility');

// Scalar parser columns and UTF-16 reflection offsets disagree after this text.
var wide = '😀é'; function unicodeSource(x) { return x + 'é'; }
check(unicodeSource.toString(), "function unicodeSource(x) { return x + 'é'; }", 'unicode source');
check(unicodeSource(wide), '😀éé', 'unicode result');

function strictOuter() {
    'use strict';
    return function (x = this) { return x; };
}
check(strictOuter()(), undefined, 'inherited strict default receiver');
// Annex B closures keep the lexical cell after the global var is replaced.
function templateSite() { return (parts => parts)`lazy template`; }
check(templateSite(), templateSite(), 'deferred template site identity');
var retainedBlock;
{
    function blockName() { return blockName; }
    retainedBlock = blockName;
}
blockName = 42;
check(retainedBlock(), retainedBlock, 'block declaration lexical self');
var retainedIf;
if (true) function ifName() { return ifName; }
retainedIf = ifName;
ifName = 42;
check(retainedIf(), retainedIf, 'if declaration lexical self');
function shadowed(shadowed) { return shadowed; }
check(shadowed(42), 42, 'declaration parameter shadow');
function literalArguments(value = 7) { let arguments = value; return arguments; }
check(literalArguments(), 7, 'literal default body arguments');
function unusedArguments(value) { return value; }
check(unusedArguments(42), 42, 'unused arguments object');
var namedArguments = function arguments() { return arguments[0]; };
check(namedArguments(42), 42, 'implicit arguments shadows expression name');
if (typeof globalThis.eval === 'function') {
    var evaluatedArguments = globalThis.eval('(function (value = 7) { let arguments = value; return eval("arguments"); })');
    check(evaluatedArguments(), 7, 'eval preserves separate arguments and body scopes');
}
print('lazy recovery oxc closures ok');
