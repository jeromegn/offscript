function check(value, expected) {
    if (value !== expected) throw new Error(String(value) + ' !== ' + String(expected));
}
var outside = 7;
function factory(seed) {
    let captured = seed;
    return function (value) {
        let result = captured + value + outside;
        { let captured = 100; result += captured; }
        captured++;
        return result;
    };
}
var old = factory(3);
check(old(1), 111);
check(old(1), 112);
check(old(1), 113);
var fresh = factory(20);
check(fresh(2), 129);
check(old(2), 115);
function mapped(first) {
    arguments[0] += 2;
    return first + arguments.length;
}
check(mapped(2), 5);
check(mapped(2), 5);
function strictReceiver() {
    'use strict';
    return this === undefined && arguments.length === 0;
}
check(strictReceiver(), true);
check(strictReceiver(), true);
function Target() {
    this.target = new.target;
    this.value = outside + 10;
}
check(new Target().target, Target);
check(new Target().target, Target);
check(new Target().value, 17);
// Keep scalar columns and UTF-16 source descriptors across the erased range.
function unicode(value) { var café = '😀'; return café + value + outside; }
var unicodeSource = unicode.toString();
check(unicode('é'), '😀é7');
check(unicode('é'), '😀é7');
check(unicode.toString(), unicodeSource);
check(unicodeSource.indexOf("var café = '😀'") >= 0, true);
function defaults(value = outside) { return value + 1; }
check(defaults(), 8);
check(defaults(), 8);
var recursive = function self(value) { return value ? self(value - 1) + 1 : 0; };
check(recursive(3), 3);
check(recursive(3), 3);
class Context {
    #value = 9;
    method() { return this.#value + outside; }
    static make() { return function (value) { var result = value + outside; return result + 1; }; }
}
check(new Context().method(), 16);
check(new Context().method(), 16);
var contextual = Context.make();
check(contextual(2), 10);
check(contextual(2), 10);
// Both concise arrows share their end token with the returned ordinary body.
var sharedEndFactory = () => () => function (value) {
    var doubled = value * 2;
    return doubled + outside;
};
var sharedEndLeaf = sharedEndFactory()();
check(sharedEndLeaf(2), 11);
check(sharedEndLeaf(3), 13);
check(sharedEndFactory()()(4), 15);
check(sharedEndLeaf.toString().indexOf('var doubled = value * 2;') >= 0, true);
print('tier0 lazy parse ok');
