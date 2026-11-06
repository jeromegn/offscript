function check(actual, expected) {
    if (actual !== expected) throw new Error('preparse method: ' + actual + ' != ' + expected);
}
let outside = 3;
class Counter {
    constructor(value) { this.value = value; }
    read(add) { return this.value + outside + add; }
    get result() { return this.read(1); }
    set result(value) { this.value = value - outside; }
    factory(add) { const captured = this.value + add; return () => captured + outside; }
    static read() { return outside; }
    ['literal'](value) { return value + outside; }
}
const counter = new Counter(4);
check(counter.read(2), 9);
check(counter.result, 8);
counter.result = 10;
check(counter.value, 7);
check(counter.factory(2)(), 12);
check(Counter.read(), 3);
check(counter.literal(5), 8);
const object = {
    value: 2,
    read(add) { return this.value + add + outside; },
    get result() { return this.read(1); },
    set result(value) { this.value = value; }
};
check(object.read(5), 10);
check(object.result, 6);
object.result = 9;
check(object.value, 9);
class Derived extends Counter {
    #value = 6;
    read(add) { return super.read(add) + this.#value; }
    privateRead() { return this.#value; }
}
check(new Derived(4).read(2), 15);
check(new Derived(4).privateRead(), 6);
// Creation keys that need enclosing function context must keep full bodies.
function computed(seed) {
    class Methods {
        [seed + 1](value) { return value + seed; }
        [new.target ? 'created' : 'called']() { return seed; }
    }
    return new Methods;
}
check(computed(4)[5](3), 7);
check(computed(4).called(), 4);
check((new computed(4)).created(), 4);
// Unique method parameters and inherited class strictness still validate.
var maybeEval = globalThis.eval;
if (typeof maybeEval === 'function') {
    for (const source of [
        'class Bad { method(a, a) { return a; } }',
        'class Bad { method() { return 010; } }',
        'class Bad { method() { return "\\7"; } }',
        'class Bad { method() { return delete local; } }',
        '({method(a, a) { return a; }});'
    ]) {
        let caught = false;
        try { maybeEval(source); } catch (e) { caught = e instanceof SyntaxError; }
        check(caught, true);
    }
}
print('preparse methods ok');
