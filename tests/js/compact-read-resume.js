// A failed own slot probe resumes at the prototype with the original receiver.
function eq(value, expected) {
    if (value !== expected) throw new Error(String(value) + ' !== ' + String(expected));
}
function read(object, key) { return object[key]; }
function named(object) { return object.answer; }

const base = { a: 0, b: 1, c: 2, d: 3, e: 4, f: 5 };
const child = { a: 0, b: 1, c: 2, d: 3, e: 4, f: 5, answer: 42 };
const key = ['ans', 'wer'].join('');
for (let i = 0; i < 40; i++) {
    eq(read(child, key), 42);
    eq(read(base, key), undefined);
    eq(read(base, 'f'), 5);
}
const record = { tag: 4 };
Object.setPrototypeOf(record, base);
eq(named(record), undefined);
let calls = 0;
Object.defineProperty(base, key, {
    configurable: true,
    get() { calls++; return this.tag + 1; }
});
eq(named(record), 5);
eq(read(record, key), 5);
eq(calls, 2);
Object.defineProperty(record, key, { value: undefined, configurable: true });
eq(read(record, key), undefined);
eq(named(record), undefined);
eq(calls, 2);
delete record.answer;
eq(named(record), 5);
eq(calls, 3);
delete base.answer;
eq(read(record, key), undefined);

// Both ordinary and callable proxies in the chain receive [[Get]] exactly once.
for (const target of [{}, function () {}]) {
    const seen = [];
    const proxy = new Proxy(target, {
        get(t, name, receiver) {
            eq(receiver, record);
            seen.push(name);
            return receiver.tag;
        }
    });
    Object.setPrototypeOf(record, proxy);
    eq(named(record), 4);
    const fresh = ['dynamic', calls, 'name'].join('-');
    eq(read(record, fresh), 4);
    eq(seen.join(','), key + ',' + fresh);
}
Object.setPrototypeOf(record, null);
eq(named(record), undefined);

// Iterator result fields also use the generic named read inside the runtime.
let step = 0;
const resultPrototype = {
    get done() { return this.index > 1; },
    get value() { return this.index + 10; }
};
const iterable = {
    [Symbol.iterator]() { return this; },
    next() { return { __proto__: resultPrototype, index: step++ }; }
};
eq(Array.from(iterable).join(','), '10,11');
eq(step, 3);
print('compact read resume ok');
