// Reads that pass levels lacking the name are answered by shape and map
// filters. Every way a level can gain, lose or intercept the name must still
// be observed by an already warm reader.
function eq(value, expected, label) {
    if (value !== expected) throw new Error(label + ': ' + String(value) + ' !== ' + String(expected));
}
const named = object => object.target;
const keyed = (object, key) => object[key];
const joined = ['tar', 'get'].join('');
function both(object, expected, label) {
    for (let i = 0; i < 20; i++) {
        eq(named(object), expected, label + ' named');
        eq(keyed(object, joined), expected, label + ' keyed');
        eq(keyed(object, 'target'), expected, label + ' literal');
    }
}

// Compact levels, including enough keys for filter collisions.
const wide = {};
for (let i = 0; i < 60; i++) wide['field' + i] = i;
const middle = Object.create(wide, { own: { value: 1 } });
const leaf = Object.create(middle);
leaf.self = 1;
both(leaf, undefined, 'absent');
for (let i = 0; i < 60; i++) eq(keyed(leaf, 'field' + i), i, 'wide field');
for (let i = 60; i < 120; i++) eq(keyed(leaf, 'field' + i), undefined, 'wide absent');
wide.target = 'wide';
both(leaf, 'wide', 'gained');
middle.target = 'middle';
both(leaf, 'middle', 'shadowed');
delete middle.target;
both(leaf, 'wide', 'unshadowed');

// Dictionary levels: deletion, a computed name, then a live accessor.
const dictionary = {};
for (let i = 0; i < 100; i++) dictionary['entry' + i] = i;
for (let i = 0; i < 90; i++) delete dictionary['entry' + i];
const child = Object.create(dictionary);
child.id = 7;
both(child, undefined, 'dictionary absent');
eq(keyed(child, 'entry95'), 95, 'dictionary entry');
eq(keyed(child, 'entry5'), undefined, 'dictionary deleted');
dictionary[joined] = 'late';
both(child, 'late', 'dictionary gained');
delete dictionary[joined];
both(child, undefined, 'dictionary lost');
Object.defineProperty(dictionary, joined, { configurable: true, get() { return this.id; } });
both(child, 7, 'dictionary getter');

// Functions and class statics along the chain.
class Base {}
class Derived extends Base {}
both(Derived, undefined, 'static absent');
Base.target = 'static';
both(Derived, 'static', 'static gained');
delete Base.target;
Function.prototype.target = 'function';
both(Derived, 'function', 'function prototype');
delete Function.prototype.target;
both(Derived, undefined, 'static lost');

// Symbols through plain objects, arrays, functions, wrappers and proxies.
const mark = Symbol('mark');
const symbol = object => object[mark];
function sym(object, expected, label) {
    for (let i = 0; i < 20; i++) eq(symbol(object), expected, label);
}
const root = { a: 1 };
const inner = Object.create(root);
const receiver = Object.create(inner);
sym(receiver, undefined, 'symbol absent');
root[mark] = 'root';
sym(receiver, 'root', 'symbol gained');
Object.defineProperty(inner, mark, { configurable: true, get() { return this; } });
sym(receiver, receiver, 'symbol getter receiver');
Object.defineProperty(inner, mark, { configurable: true, get: undefined, set() {} });
sym(receiver, undefined, 'symbol setter only');
delete inner[mark];
sym(receiver, 'root', 'symbol restored');

const array = [1, 2];
sym(array, undefined, 'array absent');
Array.prototype[mark] = 'array prototype';
sym(array, 'array prototype', 'array inherited');
array[mark] = 'array own';
sym(array, 'array own', 'array own');
delete array[mark];
delete Array.prototype[mark];
sym(array, undefined, 'array lost');
sym(Object.create(array), undefined, 'array in chain');
array[mark] = 3;
sym(Object.create(array), 3, 'array holder in chain');

sym(Derived, undefined, 'class absent');
Base[mark] = 'class';
sym(Derived, 'class', 'class inherited');
sym(new Map(), undefined, 'map absent');
Object.prototype[mark] = 'object';
for (const value of [new Map(), new Date(0), /x/, 5, 'text', true, [], () => 1]) {
    sym(value, 'object', 'object prototype');
}
delete Object.prototype[mark];
sym(Object.create(null), undefined, 'null prototype');

const seen = [];
const proxy = new Proxy({}, {
    get(target, key, from) { seen.push(key); return from.tag; }
});
const viaProxy = Object.create(Object.create(proxy));
viaProxy.tag = 'proxied';
eq(symbol(viaProxy), 'proxied', 'symbol proxy');
eq(named(viaProxy), 'proxied', 'named proxy');
eq(keyed(viaProxy, joined), 'proxied', 'keyed proxy');
eq(seen.length, 3, 'proxy traps');
eq(seen[0], mark, 'proxy symbol key');
eq(seen[1], 'target', 'proxy named key');

// Internal symbol lookups share the same chain.
const tagged = Object.create(Object.create({ [Symbol.toStringTag]: 'Tagged' }));
eq(Object.prototype.toString.call(tagged), '[object Tagged]', 'toStringTag');
class Listed extends Array {}
eq([...Listed.from([1, 2, 3])].join(), '1,2,3', 'array iterator');
class Even { static [Symbol.hasInstance](n) { return n % 2 === 0; } }
class Sub extends Even {}
eq(4 instanceof Sub, true, 'hasInstance');
eq(3 instanceof Sub, false, 'hasInstance miss');
console.log('ok');
