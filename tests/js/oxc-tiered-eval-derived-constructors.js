function derivedCheck(actual, expected) {
    if (!Object.is(actual, expected)) throw new Error(String(actual) + ' != ' + String(expected));
}
if (typeof eval === 'function' && typeof Function === 'function') {
    var derivedEval = eval;
    var declaration = derivedEval(`(function(seed) {
        class Base {
            constructor(value) { this.value = value; this.target = new.target; }
        }
        class Item extends Base {
            constructor(value = seed) {
                super(value + seed);
                this.args = arguments.length;
                this.ownTarget = new.target;
                this.read = () => this.value + seed;
            }
            self() { return Item; }
        }
        return Item;
    })`);
    var expression = derivedEval(`(function(Base, seed) {
        return class Named extends Base {
            constructor(value) { super(...[value + seed]); }
            self() { return Named; }
        };
    })`);
    var variables = derivedEval(`(function(Base, seed) {
        const Item = class extends Base { constructor() { super(seed); } };
        return Item;
    })`);
    var assignment = derivedEval(`(function(Base, seed) {
        var Item;
        Item = class extends Base { constructor(value) { super(value + seed); } };
        return Item;
    })`);
    var returns = derivedEval(`(function(Base, seed) {
        class ObjectResult extends Base { constructor() { return {value: seed}; } }
        class Primitive extends Base { constructor() { super(seed); return 17; } }
        class Early extends Base { constructor() { return; } }
        class NullBase extends null { constructor() { return {value: seed + 1}; } }
        class Before extends Base { constructor() { this.value = seed; super(); } }
        class Twice extends Base { constructor() { super(seed); super(seed + 1); } }
        class Caught extends Base { constructor() { try { this.value; } catch (error) { super(seed); } } }
        return [ObjectResult, Primitive, Early, NullBase, Before, Twice, Caught];
    })`);
    var nested = derivedEval(`(function(Base, seed) {
        class Outer extends Base {
            constructor(value) {
                super(value);
                class Inner extends Base { constructor() { super(value + seed); } }
                this.inner = new Inner();
            }
        }
        return Outer;
    })`);
    function Base(value) { this.value = value; this.target = new.target; }
    var saved;
    for (var i = 0; i < 8; i++) {
        var Item = declaration(i), item = new Item();
        derivedCheck(item.value, i * 2);
        derivedCheck(item.args, 0);
        derivedCheck(item.target, Item);
        derivedCheck(item.ownTarget, Item);
        derivedCheck(item.read(), i * 3);
        derivedCheck(item.self(), Item);
        derivedCheck(Item.length, 0);
        derivedCheck(Item.name, 'Item');
        derivedCheck(Item.toString().includes('class Item extends Base'), true);
        derivedCheck(Item.prototype.constructor, Item);
        var Alternate = function() {};
        var reflected = Reflect.construct(Item, [5], Alternate);
        derivedCheck(reflected.target, Alternate);
        derivedCheck(reflected.ownTarget, Alternate);
        derivedCheck(Object.getPrototypeOf(reflected), Alternate.prototype);
        derivedCheck(reflected.read(), 5 + i * 2);
        var failed = false;
        try { Item(); } catch (error) { failed = error instanceof TypeError; }
        derivedCheck(failed, true);
        if (saved) derivedCheck(saved.read(), (i - 1) * 3);
        saved = item;
        var Named = expression(Base, i), named = new Named(10);
        derivedCheck(named.value, i + 10);
        derivedCheck(named.self(), Named);
        derivedCheck(Named.length, 1);
        derivedCheck(Named.toString().startsWith('class Named extends Base'), true);
        // Setup recipes must propagate heritage errors out of their private
        // class-name Scope without affecting the next factory invocation.
        failed = false;
        try { expression(17, i); } catch (error) { failed = error instanceof TypeError; }
        derivedCheck(failed, true);
        var InvalidPrototype = function() {};
        InvalidPrototype.prototype = 17;
        failed = false;
        try { expression(InvalidPrototype, i); } catch (error) { failed = error instanceof TypeError; }
        derivedCheck(failed, true);
        var Variable = variables(Base, i), Assigned = assignment(Base, i);
        derivedCheck(Variable.name, 'Item');
        derivedCheck(new Variable().value, i);
        derivedCheck(Assigned.name, 'Item');
        derivedCheck(new Assigned(4).value, i + 4);
        var Override = expression(function(value) { return {value: value + 1}; }, i);
        derivedCheck(new Override(4).value, i + 5);
        var list = returns(Base, i);
        derivedCheck(new list[0]().value, i);
        derivedCheck(new list[3]().value, i + 1);
        derivedCheck(new list[6]().value, i);
        for (var index of [1, 2, 4, 5]) {
            failed = false;
            try { new list[index](); } catch (error) {
                failed = error instanceof (index === 1 ? TypeError : ReferenceError);
            }
            derivedCheck(failed, true);
        }
        derivedCheck(new (nested(Base, i))(2).inner.value, i + 2);
    }
    // Reflection endpoints must use UTF-16 offsets, and eval captures the caller.
    var unicode = derivedEval('/* 🦊 */ (function(Base, seed) { return class Unicode extends Base { constructor() { super(seed); } }; })');
    var direct = new Function('Base', 'seed', 'return eval("(class Direct extends Base { constructor() { super(seed); } })")');
    for (var i = 0; i < 8; i++) {
        var Unicode = unicode(Base, i), Direct = direct(Base, i);
        derivedCheck(new Unicode().value, i);
        derivedCheck(Unicode.toString(), 'class Unicode extends Base { constructor() { super(seed); } }');
        derivedCheck(new Direct().value, i);
        derivedCheck(Direct.toString(), 'class Direct extends Base { constructor() { super(seed); } }');
    }
}
print('oxc tiered eval derived constructors ok');
