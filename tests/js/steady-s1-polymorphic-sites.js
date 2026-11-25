"use strict";

function expect(actual, wanted) {
    if (actual !== wanted) throw new Error("expected " + wanted + ", got " + actual);
}

function read(o) { return o.item; }
function numericRead(o) { return o.item - 1; }
function write(o, value) { o.item = value; }
function invoke(o) { return o.perform(); }

const a = {item: 0, receiver: 100};
const b = {prefix: 0, item: 1, receiver: 200};
const c = {prefix: 0, second: 0, item: 2, receiver: 300};
const d = {prefix: 0, second: 0, third: 0, item: 3, receiver: 400};
const objects = [a, b, c, d];
for (let n = 2; n <= 4; n++) {
    for (let i = 0; i < 240; i++) {
        const object = objects[i % n];
        write(object, i);
        expect(read(object), i);
        expect(numericRead(object), i - 1);
    }
}

// Both layouts place the member at slot zero, but own distinct shapes.
function replaceSharedSlot(object, value) { object.member = value; }
function getSharedSlot(object) { return object.member; }
const sharedA = {member: 0, left: true};
const sharedB = {member: 0, right: true};
for (let i = 0; i < 200; i++) {
    const object = i % 2 ? sharedA : sharedB;
    replaceSharedSlot(object, i);
    expect(getSharedSlot(object), i);
}
expect(sharedA.member, 199);
expect(sharedB.member, 198);

// The same named site also visits the array and function cache layouts.
const array = [];
function callable() {}
array.item = 501;
callable.item = 502;
expect(read(array), 501);
expect(read(callable), 502);
expect(read(a), 236);
expect(read(d), 239);

function readLength(value) { return value.length; }
const lengthA = {length: 7};
const lengthB = {prefix: 0, length: 8};
for (let i = 0; i < 100; i++) {
    expect(readLength(lengthA), 7);
    expect(readLength(lengthB), 8);
    expect(readLength(array), 0);
    expect(readLength("sample"), 6);
}

const inherited = {perform() { return this.receiver; }};
for (let i = 0; i < objects.length; i++) {
    Object.setPrototypeOf(objects[i], inherited);
    objects[i].perform = function () { return this.receiver + 1; };
}
for (let i = 0; i < 200; i++) expect(invoke(objects[i % 4]), (i % 4 + 1) * 100 + 1);
delete b.perform;
expect(invoke(b), 200);
Object.defineProperty(inherited, "perform", {
    get() { return function () { return this.receiver + 2; }; }
});
expect(invoke(b), 202);
expect(invoke(c), 301);

let assigned = -1;
Object.defineProperty(c, "item", {
    get() { return this.receiver + assigned; },
    set(value) { assigned = value; },
    configurable: true
});
write(c, 5);
expect(assigned, 5);
expect(read(c), 305);
expect(numericRead(c), 304);
Object.defineProperty(b, "item", {value: 19, writable: false, configurable: true});
let rejected = false;
try { write(b, 6); } catch (error) { rejected = error instanceof TypeError; }
expect(rejected, true);
expect(read(b), 19);
Object.defineProperty(b, "item", {writable: true});
write(b, 6);
expect(read(b), 6);

delete d.item;
Object.defineProperty(inherited, "item", {
    get() { return this.receiver + assigned; },
    set(value) { assigned = value + this.receiver; },
});
write(d, 9);
expect(assigned, 409);
expect(read(d), 809);
Object.defineProperty(d, "item", {value: 12, writable: true});
write(d, 13);
expect(read(d), 13);
expect(read(a), 236);

// Generate transient shapes across collections, while live site entries
// still point to the four layouts above.
const keys = ["s1k0", "s1k1", "s1k2", "s1k3", "s1k4", "s1k5", "s1k6", "s1k7", "s1k8", "s1k9"];
for (let round = 0; round < 3; round++) {
    for (let mask = 1; mask < 1024; mask++) {
        const temporary = {};
        for (let bit = 0; bit < keys.length; bit++) {
            if (mask & (1 << bit)) temporary[keys[(bit + round) % keys.length]] = bit;
        }
        Object.defineProperty(temporary, "item", {value: mask, writable: true});
        expect(read(temporary), mask);
        write(temporary, mask + 1);
        expect(read(temporary), mask + 1);
    }
    if (typeof JAWSM !== "undefined") JAWSM.collectGarbage();
    else if (typeof gc === "function") gc();
    expect(read(a), 236);
    expect(read(b), 6);
    expect(read(c), 709);
    expect(read(d), 13);
}
