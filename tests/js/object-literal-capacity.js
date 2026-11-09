function check(value, message) {
    if (!value) throw new Error('object-literal-capacity: ' + message);
}

function one(value) { return {a: value}; }
function three(value) { return {a: value, b: 2, c: 3}; }
function five(value) { return {a: value, b: 2, c: 3, d: 4, e: 5}; }
var factories = [one, three, five];
var names = ['a', 'a,b,c', 'a,b,c,d,e'];
for (var i = 0; i < 80; i++) {
    for (var kind = 0; kind < factories.length; kind++) {
        var object = factories[kind](i);
        var independent = factories[kind](-1);
        check(Object.keys(object).join(',') === names[kind], 'logical count before append');
        check(Reflect.ownKeys(object).length === kind * 2 + 1, 'no padding property');
        object.next = i + 1;
        check(object.a === i && object.next === i + 1, 'append values');
        check(Object.keys(object).join(',') === names[kind] + ',next', 'append order');
        check(independent.a === -1 && !Object.hasOwn(independent, 'next'), 'independent backing');
        var descriptor = Object.getOwnPropertyDescriptor(object, 'next');
        check(descriptor.writable && descriptor.enumerable && descriptor.configurable, 'append attributes');
        delete object.a;
        object.a = 42;
        check(Object.keys(object).slice(-1)[0] === 'a' && object.a === 42, 'delete and readd');
        Object.freeze(independent);
        check(Object.isFrozen(independent) && independent.a === -1, 'freeze logical slots');
        check(Object.keys(independent).join(',') === names[kind], 'frozen key count');
    }
}
var dictionary = five(1);
for (var key = 0; key < 70; key++) dictionary['key' + key] = key;
check(Object.keys(dictionary).length === 75 && dictionary.key69 === 69, 'dictionary growth');
var evaluation = '';
function value(n) { evaluation += n; return n; }
var ordered = {a: value(1), b: value(2), c: value(3)};
check(evaluation === '123' && ordered.c === 3, 'value evaluation order');
var symbol = Symbol('extra');
ordered[symbol] = 7;
check(ordered[symbol] === 7 && Reflect.ownKeys(ordered).length === 4, 'symbol fallback');
var named = {method: function () { return 1; }};
check(named.method.name === 'method' && named.method() === 1, 'inferred function name');
print('object literal capacity ok');
