"use strict";

function expect(actual, wanted) {
    if (actual !== wanted) throw new Error("expected " + wanted + ", got " + actual);
}

function get(receiver, key) { return receiver[key]; }

const object = {receiver: 12};
const dictionary = {discard: 0, receiver: 20};
delete dictionary.discard;
const key = ["s1Computed", "Member"].join("");
const unknown = ["a name absent from", "the compiled name table"].join(" ");
const bare = Object.create(null);

for (let i = 0; i < 100; i++) {
    expect(get(object, key), undefined);
    expect(get(dictionary, key), undefined);
    expect(get(object, unknown), undefined);
    expect(get(bare, key), undefined);
}

Object.defineProperty(Object.prototype, "s1ComputedMember", {
    get() { return this.receiver + 1; },
    configurable: true
});
try {
    expect(get(object, key), 13);
    expect(get(dictionary, key), 21);
    expect(get(bare, key), undefined);
    Object.defineProperty(object, key, {value: 5, configurable: true});
    expect(get(object, key), 5);
    delete object[key];
    expect(get(object, key), 13);
} finally {
    delete Object.prototype.s1ComputedMember;
}
expect(get(object, key), undefined);
expect(get(dictionary, key), undefined);

const proxy = new Proxy({}, {
    get(target, name, receiver) {
        expect(name, key);
        expect(receiver, object);
        return 31;
    }
});
Object.setPrototypeOf(object, proxy);
expect(get(object, key), 31);

const arrayParent = [42];
Object.setPrototypeOf(object, arrayParent);
expect(get(object, ["", "0"].join("")), 42);
