// Class descriptors can hide in parameter defaults, heritage, keys and fields.
function irrelevant(x) { return x * 2 + 1; }
function parameter(C = class { value = 3; }) { return new C().value; }
const arrow = (C = class { value = 5; }) => new C().value;
function factory() {
    return class extends (class { base = 7; }) {
        static Nested = class { value = 11; };
        nested = new (class { value = 13; })();
        [(class { static key = 'computed'; }).key] = 17;
        static {
            class Local { value = 19; }
            this.local = new Local().value;
        }
        method() { return () => this.base + this.nested.value + this.computed; }
    };
}
const C = factory();
const c = new C();
if (parameter() !== 3 || arrow() !== 5 || c.method()() !== 37 ||
    new C.Nested().value !== 11 || C.local !== 19 || irrelevant(3) !== 7) {
    throw new Error('class descriptor discovery');
}
// Descendants remain admitted through parameter and returned closures.
function closure(fn = () => () => 23) { return fn()(); }
if (closure() !== 23) throw new Error('descendant discovery');
// A rejected deferred plan must still emit later closures and binding layouts.
function rejectedPlan(x) {
    /x/.test('x');
    let value = x;
    return function() { return value + 1; };
}
if (rejectedPlan(23)() !== 24) throw new Error('rejected plan descendants');
