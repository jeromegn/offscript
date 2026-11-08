function constructorCheck(actual, expected) {
    if (!Object.is(actual, expected)) throw new Error(String(actual) + ' != ' + String(expected));
}
if (typeof eval === 'function' && typeof Function === 'function') {
    var constructorEval = eval;
    var declaration = constructorEval(`(function(seed) {
        class Item {
            constructor(value = seed) {
                this.value = value;
                this.target = new.target;
                this.args = arguments.length;
                this.read = () => this.value + seed;
            }
            self() { return Item; }
        }
        return Item;
    })`);
    var expression = constructorEval(`(function(seed) {
        return class Named {
            constructor(value) { this.value = value + seed; }
            self() { return Named; }
        };
    })`);
    var variables = constructorEval(`(function(seed) {
        const Item = class { constructor() { this.value = seed; } };
        return Item;
    })`);
    var assignment = constructorEval(`(function(seed) {
        var Item;
        Item = class { constructor(value) { this.value = seed + value; } };
        return Item;
    })`);
    var returns = constructorEval(`(function(seed) {
        class Primitive { constructor() { this.value = seed; return 17; } }
        class ObjectResult { constructor() { return {value: seed + 1}; } }
        class Early { constructor(value) { if (value) return; this.value = seed; } }
        return [Primitive, ObjectResult, Early];
    })`);
    var nested = constructorEval(`(function(seed) {
        class Outer {
            constructor(value) {
                class Inner { constructor() { this.value = value + seed; } }
                this.inner = new Inner();
            }
        }
        return Outer;
    })`);
    var saved;
    for (var i = 0; i < 8; i++) {
        var Item = declaration(i), item = new Item();
        constructorCheck(item.value, i);
        constructorCheck(item.args, 0);
        constructorCheck(item.target, Item);
        constructorCheck(item.read(), i * 2);
        constructorCheck(item.self(), Item);
        constructorCheck(Item.length, 0);
        constructorCheck(Item.name, 'Item');
        constructorCheck(Item.toString().includes('class Item'), true);
        constructorCheck(Item.toString().includes('constructor(value = seed)'), true);
        constructorCheck(Item.prototype.constructor, Item);
        var explicit = new Item(3);
        constructorCheck(explicit.args, 1);
        constructorCheck(explicit.read(), 3 + i);
        var Alternate = function() {};
        var reflected = Reflect.construct(Item, [5], Alternate);
        constructorCheck(reflected.target, Alternate);
        constructorCheck(Object.getPrototypeOf(reflected), Alternate.prototype);
        constructorCheck(reflected.read(), 5 + i);
        var failed = false;
        try { Item(); } catch (error) { failed = error instanceof TypeError; }
        constructorCheck(failed, true);
        if (saved) constructorCheck(saved.read(), (i - 1) * 2);
        saved = item;
        var Named = expression(i), named = new Named(10);
        constructorCheck(named.value, i + 10);
        constructorCheck(named.self(), Named);
        constructorCheck(Named.length, 1);
        constructorCheck(Named.toString().startsWith('class Named'), true);
        var Variable = variables(i), Assigned = assignment(i);
        constructorCheck(Variable.name, 'Item');
        constructorCheck(new Variable().value, i);
        constructorCheck(Assigned.name, 'Item');
        constructorCheck(new Assigned(4).value, i + 4);
        var list = returns(i);
        constructorCheck(new list[0]().value, i);
        constructorCheck(new list[1]().value, i + 1);
        constructorCheck(new list[2](false).value, i);
        constructorCheck(new list[2](true).value, undefined);
        constructorCheck(new (nested(i))(2).inner.value, i + 2);
    }
    // UTF-16 reflection endpoints differ from byte offsets after this prefix.
    var unicode = constructorEval('/* 🦊 */ (function(seed) { return class Unicode { constructor() { this.value = seed; } }; })');
    var direct = new Function('seed', 'return eval("(class Direct { constructor() { this.value = seed; } })")');
    for (var i = 0; i < 8; i++) {
        var Unicode = unicode(i), Direct = direct(i);
        constructorCheck(new Unicode().value, i);
        constructorCheck(Unicode.toString(), 'class Unicode { constructor() { this.value = seed; } }');
        constructorCheck(new Direct().value, i);
        constructorCheck(Direct.toString(), 'class Direct { constructor() { this.value = seed; } }');
    }
}
print('oxc tiered eval base constructors ok');
