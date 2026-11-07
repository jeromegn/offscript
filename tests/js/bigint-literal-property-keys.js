(function() {
    function same(actual, expected, label) {
        if (actual !== expected) throw new Error(label + ': ' + actual + ' !== ' + expected);
    }
    var object = {0n: 'zero', 0x10n: 'hex', 1_000n: 'separator',
        9007199254740993n: 'large', 1e21: 'exponent', [2n]: 'computed'};
    same(object['0'], 'zero', 'zero key');
    same(object['16'], 'hex', 'radix key');
    same(object['1000'], 'separator', 'separator key');
    same(object['9007199254740993'], 'large', 'exact large key');
    same(object['1e+21'], 'exponent', 'numeric key spelling');
    same(object['2'], 'computed', 'computed BigInt key');
    same(Object.keys(object).join(','), '0,2,16,1000,9007199254740993,1e+21', 'key order');
    var duplicate = {0x10n: 1, '16': 2, [16n]: 3};
    same(Object.keys(duplicate).join(','), '16', 'canonical duplicate');
    same(duplicate[16], 3, 'last definition');
    var methods = {1n: function() { return 'function'; },
        0b10n() { return 'method'; },
        get 0o10n() { return 'getter'; },
        set 0o10n(value) { this.saved = value; }};
    same(methods[1](), 'function', 'object function');
    same(methods[1].name, '1', 'inferred function name');
    same(methods[2](), 'method', 'object method');
    same(methods[2].name, '2', 'method name');
    same(methods[8], 'getter', 'object getter');
    methods[8] = 'setter';
    same(methods.saved, 'setter', 'object setter');
    var descriptor = Object.getOwnPropertyDescriptor(methods, '8');
    same(descriptor.get.name, 'get 8', 'getter name');
    same(descriptor.set.name, 'set 8', 'setter name');
    class Keys {
        0x10n() { return 'instance'; }
        static 9007199254740993n() { return 'static'; }
        1_000n = 'field';
        static 0b11n = 'static field';
        get 0o10n() { return this[1000]; }
        set 0o10n(value) { this[1000] = value; }
        [4n]() { return 'computed method'; }
    }
    var instance = new Keys();
    same(instance[16](), 'instance', 'class method');
    same(instance[16].name, '16', 'class method name');
    same(Keys['9007199254740993'](), 'static', 'static class method');
    same(instance[1000], 'field', 'class field');
    same(Keys[3], 'static field', 'static class field');
    same(instance[8], 'field', 'class getter');
    instance[8] = 'changed';
    same(instance[1000], 'changed', 'class setter');
    same(instance[4](), 'computed method', 'computed class method');
    var {0x10n: radix, 9007199254740993n: large, [2n]: computed} = object;
    same(radix, 'hex', 'destructuring literal key');
    same(large, 'large', 'destructuring large key');
    same(computed, 'computed', 'destructuring computed key');
    var assigned;
    ({0b10n: assigned} = object);
    same(assigned, 'computed', 'assignment pattern key');
})();
print('BigInt property keys ok');
