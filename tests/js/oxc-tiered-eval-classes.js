function classCheck(actual, expected) {
    if (!Object.is(actual, expected)) throw new Error(String(actual) + ' != ' + String(expected));
}
if (typeof eval === 'function' && typeof Function === 'function') {
    var classEval = eval;
    // Each class setup is an interpreter island; methods keep their own
    // counters and capture the scope of this particular factory invocation.
    var declarations = classEval(`(function(seed) {
        class Item {
            value() { return seed; }
            get doubled() { return this.value() * 2; }
            set changed(value) { seed = value; }
            static nameRead() { return Item.name; }
        }
        return Item;
    })`);
    var variables = classEval(`(function(seed) {
        var before = seed++, Item = class { value() { return seed; } }, after = seed++;
        let Other = class { value() { return before + after; } };
        const Last = class { value() { return Other.name; } };
        return [Item, Other, Last, seed];
    })`);
    var expressions = classEval(`(function(seed, base) {
        return class Named extends base { value() { return seed; } self() { return Named; } };
    })`);
    var assignments = classEval(`(function(seed, target) {
        var Local;
        Local = class { value() { return seed; } };
        target["Assigned"] = class { value() { return Local.name; } };
        return target.Assigned;
    })`);
    var computed = classEval(`(function(seed, log) {
        class Computed {
            [(log.push(seed), 'value')]() { return seed; }
            [(log.push(seed + 1), 'next')]() { return () => seed + 1; }
        }
        return Computed;
    })`);
    var mixed = classEval('(function(seed, tag) { var before = /x/g; class One { value() { return seed; } } var after = /y/g; return [before, new One().value(), after, tag`value${seed}`]; })');
    var saved;
    for (var i = 0; i < 8; i++) {
        var Item = declarations(i), item = new Item();
        classCheck(item.value(), i);
        classCheck(item.doubled, i * 2);
        classCheck(Item.nameRead(), 'Item');
        classCheck(Item.toString().includes('class Item'), true);
        classCheck(Item.prototype.value.toString(), 'value() { return seed; }');
        item.changed = i + 10;
        classCheck(item.value(), i + 10);
        if (saved) classCheck(saved.value(), i + 9);
        saved = item;
        var list = variables(i);
        classCheck(new list[0]().value(), i + 2);
        classCheck(new list[1]().value(), i * 2 + 1);
        classCheck(new list[2]().value(), 'Other');
        classCheck(list[0].name, 'Item');
        classCheck(list[3], i + 2);
        var Derived = expressions(i, Item), derived = new Derived();
        classCheck(derived.value(), i);
        classCheck(derived.self(), Derived);
        classCheck(Derived.name, 'Named');
        var Assigned = assignments(i, {});
        classCheck(Assigned.name, '');
        classCheck(new Assigned().value(), 'Local');
        var log = [], Computed = computed(i, log);
        classCheck(log.join(','), i + ',' + (i + 1));
        classCheck(new Computed().value(), i);
        classCheck(new Computed().next()(), i + 1);
        var values = mixed(i, (strings, value) => strings[0] + value);
        classCheck(values[0].source, 'x');
        classCheck(values[1], i);
        classCheck(values[2].source, 'y');
        classCheck(values[3], 'value' + i);
    }
    classCheck(declarations.toString().includes('class Item'), true);
    // Direct eval returns methods retaining a caller's local binding.
    var direct = new Function('seed', 'return eval("(function() { class Direct { value() { return seed; } } return Direct; })")');
    for (var i = 0; i < 8; i++) classCheck(new (direct(i)())().value(), i);
}
print('oxc tiered eval classes ok');
