// Whole-module runs have no dynamic compiler. Keep direct eval syntax in
// source text so they can still lower this fixture; linked runs execute it all.
var indirect = globalThis.eval;
if (typeof indirect === 'function') {
  indirect(`
function directCheck(value, expected, label) {
    if (value !== expected) throw Error(label + ': ' + value);
}
function directCaller(p) {
    var local = 4;
    directCheck(eval('p + local'), p + 4, 'caller scope');
    eval('var added = 7; function readAdded() { return added + p; }');
    directCheck(added, 7, 'hoisted var');
    directCheck(readAdded(), 7 + p, 'hoisted function');
    directCheck(eval('arguments[0]'), p, 'arguments');
    eval('arguments[0] = 9');
    directCheck(p, 9, 'mapped arguments');
    directCheck(eval('this'), this, 'this');
    directCheck(eval('new.target'), new.target, 'new.target');
    directCheck(eval('let hidden = 1; hidden'), 1, 'lexical');
    directCheck(typeof hidden, 'undefined', 'lexical privacy');
    return eval('(function () { return local + p + added; })');
}
var receiver = {run: directCaller};
for (var i = 0; i < 4; i++) directCheck(receiver.run(2)(), 20, 'escaped eval closure');
new directCaller(1);
function directStrict(p) {
    'use strict';
    eval('var strictAdded = 1');
    directCheck(typeof strictAdded, 'undefined', 'inherited strict var');
    eval('function strictHidden() {}');
    directCheck(typeof ((strictHidden)), 'undefined', 'strict function and parenthesized typeof');
    eval('arguments[0] = 8');
    directCheck(p, 3, 'strict unmapped arguments');
    return eval('(function () { return this; })')();
}
for (var j = 0; j < 4; j++) directCheck(directStrict(3), undefined, 'inherited function strictness');
var dynamicOuter = 10;
function directShadow() {
    var before = function () { return dynamicOuter; };
    directCheck(before(), 10, 'before hoist');
    eval('var dynamicOuter = 12');
    directCheck(dynamicOuter, 12, 'new var shadows outer');
    return before;
}
for (var k = 0; k < 4; k++) directCheck(directShadow()(), 12, 'closure sees hoist');
function directAncestor(seed) {
    let kept = seed + 1;
    return function nested(text) { return eval(text); };
}
var directChild = directAncestor(20);
for (var n = 0; n < 4; n++) directCheck(directChild('kept'), 21, 'eval retains ancestor');
function directShadowed(eval) { return eval(3); }
directCheck(directShadowed(function (x) { return x + 1; }), 4, 'shadowed eval');
`);
}
print('tier0 direct eval ok');
