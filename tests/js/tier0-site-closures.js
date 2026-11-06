function check(value, expected) {
    if (value !== expected) throw new Error(String(value) + ' != ' + String(expected));
}
function factory(value) {
    return function (delta) { value += delta; return value; };
}
const first = factory(1), second = factory(10);
const construct = function (value) { this.value = value; };
const sloppy = function () { return this; };
const strict = function () { 'use strict'; return this; };
const named = function namedLeaf(value) { return value ? namedLeaf(0) : 9; };
const arrow = value => value + 2;
const object = {
    value: 13,
    ordinary: function () { return this.value; },
    method() { return this.value + 1; },
    *generator() { yield this.value + 2; }
};
for (let i = 0; i < 5; i++) {
    check(first(1), i + 2);
    check(second(2), 12 + i * 2);
    check(new construct(i).value, i);
    check(sloppy.call(null), globalThis);
    check(strict.call(undefined), undefined);
    check(object.ordinary(), 13);
    check(object.method(), 14);
    check(object.generator().next().value, 15);
    check(named(1), 9);
    check(arrow(i), i + 2);
}
check(first.name, '');
check(construct.name, 'construct');
check(construct.length, 1);
check(object.ordinary.name, 'ordinary');
check(construct.toString().indexOf('this.value = value;') !== -1, true);
print('site closures');
