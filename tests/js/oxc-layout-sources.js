// UTF-8 offsets, nested/expression bodies, and script directives must survive
// recorded-layout compilation and a later revision of the same script.
'use strict';
function mémoire(value) {
    const suffix = 'é😀';
    return () => value + suffix;
}
function first(object) { return object.keyBefore + 1; }
function second(object) { return object.keyBefore + 2; }
function third(object) { return object.keyBefore + 3; }
const object = { keyBefore: 7 };
print([first(object), second(object), third(object)].join(','));
print(mémoire('λ')());
const arrow = () => 42;
print(arrow.toString() === '() => 42');
print(mémoire.toString().indexOf("const suffix = 'é😀';") !== -1);
class Counter {
    #value = 2;
    next(step = 1) { this.#value += step; return this.#value; }
    make() { return () => this.#value; }
}
const counter = new Counter();
const read = counter.make();
print([counter.next(3), read()].join(' '));
function* values() { yield mémoire('ζ')(); yield arrow(); }
print(Array.from(values()).join(','));
async function later() { return mémoire('η')(); }
later().then(value => print(value));
