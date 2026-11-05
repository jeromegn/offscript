function check(value, message) {
    if (!value) throw new Error(message);
}
function factory(seed) {
    var a = function first(x) { seed += x; return seed; };
    var b = function second(x) { seed -= x; return seed; };
    var c = () => seed;
    var d = () => seed * 2;
    return [a, b, c, d];
}
function receiverFactory(value) {
    return [() => this.value + value, () => arguments[0]];
}
function namedFactory() {
    return [function alpha() { return alpha; }, function beta() { return beta; }];
}
function strictFactory() {
    'use strict';
    return function strictReceiver() { return this; };
}
function sloppyFactory() {
    return function sloppyReceiver() { return this; };
}
function firstPropertyIsland(object) {
    return {method() { return 1; }, value: object.a};
}
function secondPropertyIsland(object) {
    return {method() { return 2; }, value: object.b};
}
function regexFactory() {
    return [/a+/g, /b+/i, /a+/g];
}
function templateFactory(seed) {
    return function (tag) { return tag`shared ${seed}`; };
}
function tag(strings, value) { return [strings, value]; }
function targetFactory() {
    return () => new.target;
}
var first = factory(10), other = factory(30);
check(first[0] !== other[0] && first[2] !== other[2], 'closure identity');
check(first[0].name === 'first' && first[1].name === 'second', 'explicit names');
check(first[2].name === 'c' && first[3].name === 'd', 'inferred names');
check(first[0].length === 1 && first[2].length === 0, 'arity');
check(first[0].prototype !== other[0].prototype && first[2].prototype === undefined, 'prototype identity');
check(first[0].toString().indexOf('function first(x)') >= 0, 'source descriptor');
first[0].marker = 1;
check(other[0].marker === undefined, 'independent properties');
check(first[0](2) === 12 && first[1](3) === 9 && first[2]() === 9 && first[3]() === 18, 'shared capture');
check(other[2]() === 30, 'independent capture');
for (var n = 0; n < 5; n++) {
    var receiver = receiverFactory.call({value: 100}, n);
    check(receiver[0]() === 100 + n && receiver[1]() === n, 'lexical this and arguments');
}
for (var n = 0; n < 5; n++) {
    var names = namedFactory();
    check(names[0]() === names[0] && names[1]() === names[1], 'private function name scopes');
    check(strictFactory().call(undefined) === undefined, 'strict flag');
    check(sloppyFactory().call(undefined) === globalThis, 'sloppy flag');
    var fresh = factory(n);
    check(fresh[0](1) === n + 1 && fresh[2]() === n + 1, 'tier capture');
    var regex = regexFactory(), next = regexFactory();
    check(regex[0] !== regex[2] && regex[0] !== next[0], 'regexp identity');
    check(regex[0].test('aa') && regex[0].lastIndex === 2 && regex[2].lastIndex === 0, 'regexp state');
    check(regex[1].test('BBB'), 'regexp flags');
}
check(first[0](1) === 10 && first[2]() === 10 && other[2]() === 30, 'old closures heal with their own scope');
var propertyObject = {a: 11, b: 22};
for (var i = 0; i < 5; i++) {
    check(firstPropertyIsland(propertyObject).value === 11, 'first island cache key');
    check(secondPropertyIsland(propertyObject).value === 22, 'second island cache key');
}
var t1 = templateFactory(1), t2 = templateFactory(2), site = t1(tag)[0];
for (var n = 0; n < 5; n++) {
    check(t1(tag)[0] === site && t2(tag)[0] === site, 'template identity across closures and tiers');
    check(t2(tag)[1] === 2, 'template capture');
}
check(Object.isFrozen(site) && Object.isFrozen(site.raw), 'template frozen');
check(targetFactory()() === undefined, 'ordinary metadata');
check((new targetFactory())() === targetFactory, 'constructor metadata');
print('tier0 shared creators ok');
