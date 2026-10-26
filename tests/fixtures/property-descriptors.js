function eq(actual, expected) {
    if (actual !== expected) throw new Error(actual + ' != ' + expected);
}
var a = {}, b = {}, prefix = 'descriptor-property-';
for (var i = 0; i < 180; i++) {
    a[prefix + i] = i;
    b[prefix + (179 - i)] = i + 1000;
}
for (i = 0; i < 180; i += 3) delete a[prefix + i];
for (i = 0; i < 180; i++) {
    eq(a[prefix + i], i % 3 === 0 ? undefined : i);
    eq(b[prefix + i], 1179 - i);
}
for (i = 0; i < 180; i += 3) a[prefix + i] = i + 2000;
for (i = 0; i < 180; i++) eq(a[prefix + i], i % 3 === 0 ? i + 2000 : i);
eq(Object.keys(a).length, 180);
var keys = Object.keys(a);
eq(keys[0], prefix + 1); eq(keys[119], prefix + 179);
eq(keys[120], prefix + 0); eq(keys[179], prefix + 177);

var symbol = Symbol('kept'); a[symbol] = 7;
var shared = { count: 1 }; a.shared = shared;
var { ...copy } = a;
copy[prefix + 2] = -2; copy[symbol] = 8; copy.shared.count = 2;
eq(a[prefix + 2], 2); eq(a[symbol], 7); eq(a.shared.count, 2);
delete copy[prefix + 4]; eq(a[prefix + 4], 4);
copy[prefix + 400] = 400; eq(a[prefix + 400], undefined);

// A live descriptor can be replaced after the source's arrays grow. New keys
// added by the getter were not in the original list and must not be defined.
var descriptors = {}, target = {};
Object.defineProperty(descriptors, 'first', { enumerable: true, get: function () {
    for (var j = 0; j < 80; j++) descriptors['added-' + j] = { value: j };
    Object.defineProperty(descriptors, 'second', {
        value: { value: 22, enumerable: true }, enumerable: true, configurable: true
    });
    return { value: 11, enumerable: true };
}});
descriptors.second = { value: 2, enumerable: true };
Object.defineProperties(target, descriptors);
eq(target.first, 11); eq(target.second, 22);
eq(target['added-0'], undefined); eq(Object.keys(target).length, 2);

var object = { value: 5 }, accesses = 0;
for (i = 0; i < 24; i++) {
    Object.defineProperty(object, 'computed', {
        configurable: true, get: function () { accesses++; return this.value; }
    });
    eq(object.computed, 5);
    Object.defineProperty(object, 'computed', { configurable: true, value: i });
    eq(object.computed, i);
}
eq(accesses, 24);

// Combining getter/setter declarations reuses an internal descriptor. Moving
// its public descriptor to a map with other interned IDs must preserve names,
// accessor receivers, and independent attributes.
var computed = prefix + 'accessor';
var paired = {
    value: 10,
    get [computed]() { return this.value; },
    set [computed](next) { this.value = next; }
};
paired[computed] = 11; eq(paired[computed], 11);
var other = { value: 20 };
for (i = 0; i < 6; i++) other[prefix + 'padding-' + i] = i;
var accessorDescriptor = Object.getOwnPropertyDescriptor(paired, computed);
var descriptorKeys = Object.keys(accessorDescriptor);
eq(descriptorKeys.length, 4); eq(descriptorKeys[0], 'get'); eq(descriptorKeys[1], 'set');
eq(descriptorKeys[2], 'enumerable'); eq(descriptorKeys[3], 'configurable');
Object.defineProperty(other, computed, accessorDescriptor);
other[computed] = 21; eq(other[computed], 21); eq(paired[computed], 11);
Object.defineProperty(other, computed, { value: 30, enumerable: false, configurable: true });
eq(other[computed], 30); eq(paired[computed], 11);
eq(Object.getOwnPropertyDescriptor(paired, computed).enumerable, true);
var dataDescriptor = Object.getOwnPropertyDescriptor(other, computed);
descriptorKeys = Object.keys(dataDescriptor);
eq(descriptorKeys.length, 4); eq(descriptorKeys[0], 'value'); eq(descriptorKeys[1], 'writable');
eq(descriptorKeys[2], 'enumerable'); eq(descriptorKeys[3], 'configurable');
print('property descriptors ok');
