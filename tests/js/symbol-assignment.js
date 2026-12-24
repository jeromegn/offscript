function check(condition) {
    if (!condition) throw new Error('symbol assignment');
}
function put(target, key, value) {
    'use strict';
    target[key] = value;
}
function rejected(target, key) {
    try { put(target, key, 0); }
    catch (error) { if (error instanceof TypeError) return; throw error; }
    throw new Error('expected rejected write');
}

const a = Symbol('x'), b = Symbol('x'), c = Symbol('x');
const proto = {};
const row = { __proto__: proto, tag: 7 };
const map = new WeakMap([[row, 9]]);
for (let i = 0; i < 32; i++) {
    put(row, a, i);
    put(row, b, i + 1);
    put(row, c, i + 2);
}
check(row[a] === 31 && row[b] === 32 && row[c] === 33);
check(map.get(row) === 9 && row.tag === 7);
delete row[a];
put(row, a, 42);
const keys = Reflect.ownKeys(row);
check(keys.length === 4 && keys[0] === 'tag' && keys[1] === b && keys[2] === c && keys[3] === a);

let calls = 0;
Object.defineProperty(proto, a, { set(v) { calls++; this.tag = v; } });
put(row, a, 23);
check(row[a] === 23 && calls === 0);
delete row[a];
put(row, a, 12);
check(row.tag === 12 && calls === 1 && !Object.hasOwn(row, a));
Object.defineProperty(row, b, { set(v) { calls++; this.tag += v; } });
put(row, b, 5);
check(row.tag === 17 && calls === 2);
Object.defineProperty(proto, b, { value: 11 });
delete row[b];
rejected(row, b);
Object.preventExtensions(row);
put(row, c, 13);
check(row[c] === 13);
rejected(row, Symbol());
Object.freeze(row);
rejected(row, c);

// An inherited Proxy must receive [[Set]] with the original receiver.
const child = {};
const proxy = new Proxy({}, {
    set(target, key, value, receiver) {
        check(key === a && receiver === child && value === 55);
        calls++;
        return true;
    }
});
Object.setPrototypeOf(child, proxy);
put(child, a, 55);
check(calls === 3 && !Object.hasOwn(child, a));

// A primitive can invoke an inherited setter, including through a
// computed key that converts to a symbol. It cannot acquire an own field.
for (const primitive of [42, 'abc', true, 3n, Symbol()]) {
    const parent = Object.getPrototypeOf(primitive);
    let stored;
    Object.defineProperty(parent, a, {
        configurable: true,
        set(value) { 'use strict'; check(this === primitive); stored = value; }
    });
    put(primitive, { [Symbol.toPrimitive]() { return a; } }, 7);
    check(stored === 7);
    delete parent[a];
    rejected(primitive, a);
}
console.log('symbol assignment ok');
